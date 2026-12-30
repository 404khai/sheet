use std::sync::Arc;

use super::*;

pub(crate) fn doc() -> Document {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "f":{"kind":"element","id":"f","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},
             "styles":{"position":"absolute","left":"100px","top":"50px","width":"200px","height":"120px","background":"#ff0000"}},
        "b":{"kind":"element","id":"b","parentId":"f","order":1,"namespace":"html","tag":"div","attributes":{},
             "styles":{"width":"40px","height":"40px","background":"#0000ff"}},
        "p":{"kind":"element","id":"p","parentId":null,"order":2,"namespace":"html","tag":"div",
             "attributes":{"data-sheet-page":"Two"},"styles":{"width":"300px","height":"200px","overflow":"hidden","background":"#00ff00"}}
      },
      "roots":["f","p"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},
      "metadata":{"createdAt":1,"updatedAt":2}
    }"##;
    match Document::parse(json) {
        Ok(d) => d,
        Err(e) => panic!("sample parses: {e}"),
    }
}

fn no_images() -> &'static Images {
    static I: std::sync::OnceLock<Images> = std::sync::OnceLock::new();
    I.get_or_init(Images::default)
}

fn multi_frame(extra_css: &str, extra: &str) -> Document {
    let doc = Document::empty("multi", "Frames", 0.);
    let mut html = format!("<style>main{{background:#fefefe;border-radius:9px;overflow:hidden}} \
        p{{font:13px/18px Inter;margin:0}} strong{{color:#1234ab}} {extra_css}</style>");
    for i in 0..12 {
        html.push_str(&format!("<main style='position:absolute;left:{}px;top:{}px;width:180px;height:192px;z-index:{}'>\
            <div style='position:absolute;top:0;left:2px;z-index:3;transform:rotate(3deg);background:linear-gradient(60deg,red,blue)'>\
            <svg viewBox='0 0 20 20' width='20' height='20'><path d='M2 0L5 16L18 0Z'/></svg></div>\
            <div style='opacity:0'><p>hidden</p></div><input placeholder='find'>\
            <p style='text-shadow:1px 2px 2px red'>Frame {i}</p>", (i % 4) * 161, (i / 4) * 181, 12 - i));
        for n in 0..8 {
            html.push_str(&format!("<p>今日 <strong>layer {n}</strong> • café</p>"));
        }
        if i == 7 { html.push_str(extra); }
        html.push_str("</main>");
    }
    let import = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    doc.apply(&sheet_model::Transaction::new("Frames", import.operations)).expect("insert").document
}

#[test]
#[ignore = "native frame pipeline benchmark; see docs/performance.md"]
fn frame_pipeline() {
    use std::fmt::Write;
    use std::time::Instant;

    let mut doc = Document::empty("catalog", "Catalog", 0.);
    let skewed = std::env::var_os("SHEET_BENCH_SKEWED").is_some();
    // Four frames at a time stays within the normal HTML import limit
    // even when nearly all cards are in the first row.
    for section in 0..12 {
        let row = section / 2;
        let start = section % 2 * 4;
        let mut html = String::new();
        if section == 0 {
            html.push_str("<style>main{display:grid;grid-template-columns:repeat(3,1fr);gap:8px;overflow:hidden}
                article{padding:8px;border-radius:8px;background:linear-gradient(80deg,#fff,#e8eef8)}
                h2{font-size:17px}p{font-size:13px}strong{color:#245ac3;padding:1px 2px}</style>");
        }
        for col in start..start + 4 {
            write!(html, "<main style='position:absolute;left:{}px;top:{}px;width:790px;height:640px'>", col * 820, row * 670).expect("frame");
            // Same number of cards, concentrated in eight adjacent frames.
            let cards = if !skewed { 18 } else if row == 0 { 103 } else { 1 };
            for i in 0..cards {
                write!(html, "<article><h2>Project {row}-{col} · {i}</h2><p>Inventory <strong>{i} units</strong> remaining · आर्ट</p></article>").expect("card");
            }
            html.push_str("</main>");
        }
        let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("import");
        doc = doc.apply(&sheet_model::Transaction::new("Catalog", plan.operations)).expect("insert").document;
    }
    let samples = std::env::var("SHEET_BENCH_SAMPLES").map_or(24, |v| v.parse::<usize>().expect("samples"));
    assert!((1..=1000).contains(&samples));
    if std::env::var_os("SHEET_BENCH_BACKGROUND").is_some() {
        workers::background_thread();
    }
    eprintln!("frame workers: {}, skewed: {skewed}", workers::frame_width());
    let images = no_images();
    let mut prepare = Vec::new();
    let mut through_view = Vec::new();
    for i in 0..samples + 4 {
        let start = Instant::now();
        let (styled, layout, mut lists) = lay_out_recorded(&doc, &None, images);
        let prepared = start.elapsed().as_micros();
        let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, media: &NoMedia, images, scale: 2., skip: None };
        let view = paint.world_in(None, &|_| None, None, &mut lists, &|_, _, _, e| e);
        std::hint::black_box(&view);
        let elapsed = start.elapsed().as_micros();
        assert_eq!(paint.roots().len(), 48);
        if i >= 4 {
            prepare.push(prepared);
            through_view.push(elapsed);
        }
    }
    println!("metric,median_us,p95_us,nodes");
    for (metric, mut times) in [("prepare", prepare), ("through_view", through_view)] {
        times.sort_unstable();
        println!("{metric},{},{},{}", times[samples / 2], times[(samples * 95).div_ceil(100) - 1], doc.node_count());
    }
}

#[test]
fn recorded_frames_match_one_cascade_layout_and_paint_in_z_order() {
    let doc = multi_frame("", "");
    let roots = doc.visible_roots(&None);
    let size = page_box(&doc, &None);
    assert_eq!(roots.len(), 12);
    assert!(doc.nodes.len() >= 400);
    let (styled, layout, mut commands) = lay_out_recorded(&doc, &None, no_images());
    if workers::frames(&roots, |_| ()).is_some() {
        assert_eq!(commands.len(), roots.len());
    }
    let mut host = RuneHost { images: &|_| None };
    let (reference, single) = style_and_lay_out(&doc, &roots, size, &mut host, Default::default());
    assert_eq!(styled.by_id, reference.by_id);
    assert_eq!(layout.by_node, single.by_node);
    assert_eq!(styled.nodes.len(), reference.nodes.len());
    assert_eq!(layout.boxes.len(), single.boxes.len());
    for (a, b) in styled.nodes.iter().zip(&reference.nodes) {
        assert_eq!((a.parent, &a.children, &a.style), (b.parent, &b.children, &b.style));
    }
    for (a, b) in layout.boxes.iter().zip(&single.boxes) {
        assert_eq!((a.styled, a.rect, &a.children, &a.content), (b.styled, b.rect, &b.children, &b.content));
        assert_eq!((a.hit_bounds, a.paint_bounds), (b.hit_bounds, b.paint_bounds));
    }
    let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, scale: 1.75, skip: None, media: &NoMedia, images: no_images() };
    assert_eq!(paint.roots()[0], layout.by_node[roots.last().expect("last")]);
    for &root in paint.roots().iter() {
        let sequence = std::cell::RefCell::new(Vec::new());
        let wrap = |id: &str, rect, clips, content| {
            sequence.borrow_mut().push((id.to_owned(), rect, clips));
            content
        };
        let _ = paint.boxed_with(root, [2., 7.], &|_| None, &wrap);
        let expected = sequence.take();
        let _ = commands.paint(&paint, root, [2., 7.], &|_| None, &wrap);
        assert!(!expected.is_empty());
        assert_eq!(expected, sequence.take());
    }
    assert_eq!(commands.len(), 0);
}

#[test]
fn uneven_batches_merge_in_the_same_order_as_the_serial_page() {
    let doc = Document::empty("boards", "Boards", 0.);
    let mut html = String::new();
    for i in 0..192 {
        let content = if (32..40).contains(&i) { "<div></div>".repeat(48) } else { String::new() };
        html.push_str(&format!("<main style='position:absolute;left:{i}px;top:0;width:180px;height:120px'><div>{content}</div></main>"));
    }
    let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("frames");
    let doc = doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("insert").document;
    let roots = doc.visible_roots(&None);
    let (styled, layout, _) = lay_out_recorded(&doc, &None, no_images());
    let (reference, single) = style_and_lay_out(&doc, &roots, page_box(&doc, &None),
        &mut RuneHost { images: &|_| None }, Default::default());
    assert_eq!(styled.by_id, reference.by_id);
    assert_eq!(layout.by_node, single.by_node);
    assert_eq!(layout.boxes.len(), single.boxes.len());
    for (a, b) in layout.boxes.iter().zip(&single.boxes) {
        assert_eq!((a.styled, a.rect, &a.children), (b.styled, b.rect, &b.children));
    }
    let order = &layout.boxes[0].children;
    if let Some(chunks) = workers::record_frames(&layout, order, |indices| indices.to_vec()) {
        assert!(chunks.iter().flatten().eq(order));
    }
}

#[test]
fn recorded_paint_follows_descendant_changes_with_unchanged_synthetic_roots() {
    let doc = doc();
    let (mut styled, mut layout) = lay_out(&doc, &None, no_images());
    let root = layout.by_node["f"];
    let child = layout.by_node["b"];
    let record = |styled: &StyledTree, layout: &Layout| {
        let mut lists = DisplayLists::record(&doc, styled, layout, &[root], None);
        lists.bind(&doc, styled, layout);
        lists
    };
    let draw = |styled: &StyledTree, layout: &Layout, mut lists: DisplayLists| {
        let paint = Paint { blur_allowed: true, doc: &doc, styled, layout, scale: 1., media: &NoMedia, images: no_images(), skip: None };
        let direct = paint.boxed_with(root, [0.; 2], &|_| None, &|_, _, _, e| e).expect("direct");
        let replay = lists.paint(&paint, root, [0.; 2], &|_| None, &|_, _, _, e| e).expect("replay");
        assert_eq!(replay.children[0].vis.fill, direct.children[0].vis.fill);
        assert_eq!(replay.children[0].vis.radius, direct.children[0].vis.radius);
        (replay.children[0].vis.fill, replay.children[0].vis.radius)
    };
    let original = draw(&styled, &layout, record(&styled, &layout));
    let before_style = record(&styled, &layout);
    let node = Arc::make_mut(&mut styled.nodes[styled.by_id["b"]]);
    let style = Arc::make_mut(&mut node.style);
    style.background_color = sheet_css::Rgba::rgb8(0, 255, 0);
    style.radius = [(); 4].map(|_| [(); 2].map(|_| sheet_css::length::Length::px(12.)));
    let green = draw(&styled, &layout, before_style);
    assert_ne!(original.0, green.0);
    assert_eq!(green.1, 12.);
    let before_box = record(&styled, &layout);
    Arc::make_mut(&mut layout.boxes[child]).rect[2] = 10.;
    assert_eq!(draw(&styled, &layout, before_box), (green.0, 5.));
}

#[test]
fn recording_culls_only_paint_and_replays_after_the_view_moves() {
    let doc = multi_frame("", "");
    let bounds = [1., 1., 50., 50.];
    let (styled, layout, mut lists) = lay_out_visible(&doc, &None, no_images(), Some(bounds));
    let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, media: &NoMedia, images: no_images(), skip: None, scale: 1. };
    let roots = paint.roots();
    assert_eq!(roots.len(), 12);
    let visible = roots.iter().filter(|&&r| !paint.clipped_outside(r, bounds)).count();
    assert!((1..roots.len()).contains(&visible));
    if workers::frames(&doc.visible_roots(&None), |_| ()).is_some() {
        assert_eq!(lists.len(), visible);
    }
    for &root in roots.iter() {
        assert!(lists.paint(&paint, root, [0.; 2], &|_| None, &|_, _, _, e| e).is_some());
    }
    assert_eq!(lists.len(), 0);
}

#[test]
fn figure_styles_reach_layout_spans_and_vector_exports() {
    use sheet_layout::{Content, Host};
    let run_of = |html: &str| {
        let doc = Document::empty("figures", "Figures", 0.);
        let html = format!("<div style='position:absolute;left:0;top:0;width:400px;font:500 32px/40px Inter'>{html}</div>");
        let import = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let doc = doc.apply(&sheet_model::Transaction::new("Figures", import.operations)).expect("insert").document;
        let (_, layout) = lay_out(&doc, &None, no_images());
        let run = layout.boxes.iter().find_map(|b| match &b.content { Content::Text(run) => Some(run.clone()), _ => None }).expect("text");
        (doc, run)
    };
    let width = |html: &str| RuneHost { images: &|_| None }.measure_text(&run_of(html).1, None).0;
    let styled = |css: &str, text: &str| width(&format!("<p style=\"margin:0;{css}\">{text}</p>"));

    assert!((styled("", "1111") - styled("", "0000")).abs() > 1.0, "Inter's default figures are proportional");
    for css in ["font-variant-numeric:tabular-nums", "font-feature-settings:'tnum' 1", "font-feature-settings:'tnum'", "font-feature-settings:'zero' +1, 'tnum'+1"] {
        assert!((styled(css, "1111") - styled(css, "0000")).abs() < 0.1, "{css} gives every figure one width");
    }
    let low_level_wins = "font-variant-numeric:tabular-nums;font-feature-settings:'tnum' 0";
    assert!((styled(low_level_wins, "1111") - styled("", "1111")).abs() < 0.1);

    // Whatever the paragraph sets, a span looks like a paragraph with the same declarations after it.
    let sets = [
        "", "font-variant-numeric:normal", "font-variant-numeric:tabular-nums", "font-variant-numeric:proportional-nums",
        "font-feature-settings:normal", "font-feature-settings:'tnum' 1", "font-feature-settings:'tnum' 0", "font-feature-settings:'zero' 1",
        "font-variant-numeric:tabular-nums;font-feature-settings:'tnum' 0", "font-feature-settings:'kern' 0",
    ];
    for outer in sets {
        for inner in sets {
            for text in ["1111", "AVAVA"] {
                let whole = styled(&format!("{outer};{inner}"), text);
                let span = styled(outer, &format!("<b style=\"font-weight:500;{inner}\">{text}</b>"));
                assert!((whole - span).abs() < 0.1, "{text} in [{outer}] [{inner}]: {whole} and {span}");
            }
        }
    }
    let invalid = styled("font-feature-settings:'tnum' 1", "<b style='font-weight:500;font-feature-settings:tnum'>1111</b>");
    assert_eq!(invalid, styled("font-feature-settings:'tnum' 1", "1111"), "an invalid list is ignored");

    let (doc, _) = run_of("<p style='margin:0;font-variant-numeric:tabular-nums'>1111</p>");
    let svg = crate::vector::svg(Arc::new(doc), &opts(None, 1.0)).expect("svg").svg;
    assert!(svg.contains(r#"style="font-feature-settings:'tnum' 1""#), "{svg}");
}

#[test]
fn coupled_frames_fall_back_and_captures_keep_the_same_pixels() {
    let parallel = multi_frame("", "");
    let coupled = "main + main {--beside:1}";
    let serial = multi_frame(coupled, "");
    let (_, _, commands) = lay_out_recorded(&serial, &None, no_images());
    assert_eq!(commands.len(), 0);
    for css in [
        "main {position:static !important}",
        "main {top:auto !important;bottom:auto !important}",
    ] {
        let (_, _, lists) = lay_out_recorded(&multi_frame(css, ""), &None, no_images());
        assert_eq!(lists.len(), 0, "{css}");
    }
    let Some(whole) = capture_or_skip(parallel, &opts(None, 1.0)) else { return };
    let reference = capture_or_skip(serial, &opts(None, 1.0)).expect("serial");
    assert_eq!((whole.width, whole.height), (reference.width, reference.height));
    assert!(whole.bytes == reference.bytes);

    // Rules that stay inside a frame don't couple it to the others.
    if workers::frames(&["a", "b"], |_| ()).is_none() { return; }
    for css in [
        "main {container-type:inline-size} @container (width > 10px) {p {color:blue;font-size:9px}}",
        "p + p, main.never + main.never {color:blue} p:first-child {color:green}",
    ] {
        let doc = multi_frame(css, "<p>one</p><p>two</p>");
        let (_, _, lists) = lay_out_recorded(&doc, &None, no_images());
        assert_eq!(lists.len(), 12, "{css}");
        let serial = multi_frame(&format!("{css}{coupled}"), "<p>one</p><p>two</p>");
        let whole = capture_or_skip(doc, &opts(None, 1.0)).expect("parallel");
        let reference = capture_or_skip(serial, &opts(None, 1.0)).expect("serial");
        assert!(whole.bytes == reference.bytes, "{css}");
    }
}

/// An added page is laid out frame by frame, and must match laying out its node whole.
#[test]
fn an_added_page_laid_out_in_parts_matches_the_whole_page() {
    use sheet_model::frames::{PageSpec, page_node};
    for open in [true, false] {
        for css in ["", "p + p {margin-top:7px}", "main {container-type:inline-size} @container (width > 10px) {p {font-size:9px}}",
            "[data-sheet-page] {display:contents}", "[data-sheet-page] {display:flex} main:nth-of-type(odd) {order:2}"] {
            let mut doc = multi_frame(css, "<p>one</p><p>two</p>");
            let page = page_node(PageSpec { name: "Two", order: 9000., width: 900., height: 700., background: None, open });
            let id = page.id().to_owned();
            let frames = doc.visible_roots(&None);
            let mut ops = vec![sheet_model::Operation::NodeInsert { node: page }];
            ops.extend(frames.iter().enumerate().map(|(i, f)| sheet_model::Operation::NodeMove { id: f.clone(), parent_id: Some(id.clone()), order: i as f64 }));
            doc = doc.apply(&sheet_model::Transaction::new("Page", ops)).expect("page").document;
            let page = Some(id);
            let size = page_box(&doc, &page);
            let roots = doc.visible_roots(&page);
            let (styled, layout) = lay_out(&doc, &page, no_images());
            let (whole_styled, whole) = lay_out_live_in(&doc, &page, size, no_images(), Default::default());
            assert!(roots.len() == 1 && layout.boxes.len() > 12);
            assert_eq!((&styled.by_id, &layout.by_node), (&whole_styled.by_id, &whole.by_node), "{css}");
            assert_eq!(layout.size, whole.size);
            for (a, b) in layout.boxes.iter().zip(&whole.boxes) {
                assert_eq!((a.rect, a.styled, &a.children, a.hit_bounds, a.paint_bounds), (b.rect, b.styled, &b.children, b.hit_bounds, b.paint_bounds), "{css}");
            }
            for (a, b) in styled.nodes.iter().zip(&whole_styled.nodes) {
                assert_eq!((a.parent, &a.children, &a.style), (b.parent, &b.children, &b.style), "{css}");
            }
        }
    }
}

#[test]
fn persistent_workers_preserve_image_observations_and_keep_decodes_in_the_background() {
    use std::sync::mpsc;
    use std::time::Duration;
    let doc = multi_frame("", "<img src='asset:missing'>");
    let (sent, receive) = mpsc::channel();
    let images = Images::new(Arc::new(move |_| {
        let thread = std::thread::current();
        let _ = sent.send(thread.name().unwrap_or_default().to_owned());
        None
    }), true);
    let (wake, ready) = mpsc::channel();
    images.on_ready(move || { let _ = wake.send(()); });
    let (_, pending) = Images::awaiting(|| lay_out_recorded(&doc, &None, &images));
    assert!(pending);
    assert!(receive.recv_timeout(Duration::from_secs(5)).expect("worker").starts_with("sheet-bg-"));
    ready.recv_timeout(Duration::from_secs(5)).expect("settled");
    let (_, (waiting, failed, _)) = Images::observe(|| lay_out_recorded(&doc, &None, &images));
    assert!(!waiting && failed);
    let (_, observed) = Images::observe(|| lay_out_recorded(&multi_frame("", ""), &None, &images));
    assert_eq!(observed, (false, false, false));
}

#[test]
fn work_stealing_reuses_pool_threads_and_keeps_input_order() {
    let roots: Vec<String> = (0..120).map(|i| i.to_string()).collect();
    let work = |chunk: &[String]| {
        let thread = std::thread::current();
        (thread.id(), thread.name().unwrap_or_default().to_owned(), chunk.to_vec())
    };
    let Some(first) = workers::frames(&roots, work) else { return };
    let second = workers::frames(&roots, work).expect("frame pool");
    for run in [&first, &second] {
        assert!(run.iter().all(|(_, name, _)| name.starts_with("sheet-frame-")));
        assert!(run.iter().flat_map(|(_, _, ids)| ids.iter()).eq(&roots));
    }
    for (id, name, _) in first.iter().chain(&second) {
        assert!(second.iter().filter(|(_, n, _)| n == name).all(|(thread, _, _)| thread == id));
    }
    let bg = workers::background(|| workers::frames(&roots, work));
    if let Some(bg) = bg {
        assert!(bg.iter().all(|(_, name, _)| name.starts_with("sheet-bg-")));
    }
}

fn opts(root: Option<&str>, ratio: f32) -> CaptureOptions<'_> {
    CaptureOptions { root, width: 1440.0, pixel_ratio: ratio, format: ImageFormat::Png, images: no_images() }
}

fn decode(c: &Captured) -> image::RgbaImage {
    match image::load_from_memory(&c.bytes) {
        Ok(i) => i.to_rgba8(),
        Err(e) => panic!("capture decodes: {e}"),
    }
}

fn near(p: &image::Rgba<u8>, want: [u8; 3]) -> bool {
    p.0[..3].iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 8)
}

#[test]
fn foreground_blur_cache_requires_children_to_fit_the_group() {
    let cached = |content, moving: bool| {
        let markup = format!("<main style='position:absolute;left:-1000px;width:100px;height:100px;filter:blur(4px)'>{content}</main>");
        let empty = Document::empty("blur", "Blur", 0.0);
        let plan = empty.import_html(&markup, sheet_model::html::Target::Append { parent: None }).unwrap();
        let doc = empty.apply(&sheet_model::Transaction::new("Blur group", plan.operations)).unwrap().document;
        let images = no_images();
        let (styled, layout) = lay_out(&doc, &None, images);
        let frames = Frames::default();
        let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, images, media: &frames, skip: None, scale: 1.0 };
        let root = layout.boxes[0].children[0];
        let mut deepest = root;
        while let Some(&child) = layout.boxes[deepest].children.first() { deepest = child; }
        let moved = styled.nodes[layout.boxes[deepest].styled].node_id().filter(|_| moving);
        paint.boxed(root, [0.0, 0.0], &|id| (Some(id) == moved).then(rune::el)).unwrap().vis_flags.cache()
    };
    assert!(cached("", false));
    assert!(cached("<div style='position:absolute;left:10px;top:10px;width:20px;height:20px;background:red'></div>", false));
    assert!(!cached("<div style='position:absolute;left:1020px;top:10px;width:20px;height:20px;background:red'></div>", false));
    let nested = "<div style='width:50px;height:50px'><div style='width:20px;height:20px;background:red'></div></div>";
    assert!(cached(nested, false));
    assert!(!cached(nested, true), "a layer that moves or fades in must not freeze in the texture");
}

#[test]
fn box_pixels_draws_only_the_requested_box_at_its_own_origin() {
    let empty = Document::empty("raster", "Raster", 0.0);
    let markup = "<main style='width:100px;height:100px;background:blue'></main><aside style='position:absolute;left:26px;top:18px;width:12px;height:10px;background:#ff000080'></aside>";
    let plan = empty.import_html(markup, sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = empty.apply(&sheet_model::Transaction::new("Boxes", plan.operations)).unwrap().document;
    let (styled, layout) = lay_out(&doc, &None, no_images());
    let root = layout.boxes[0].children[1];
    let draw = |root, scale| capture::box_pixels(&doc, &styled, &layout, no_images(), root, rune::Color::BLACK, rune::Env::new(false, scale));
    assert!(draw(usize::MAX, 2.0).is_none());
    assert!(draw(root, 0.0).is_none());
    assert!(draw(root, 4096.0).is_none());
    let Some(raster) = draw(root, 2.0) else {
        assert!(std::env::var_os("RUNE_ALLOW_NO_GPU").is_some(), "expected a GPU raster");
        return;
    };
    assert_eq!(raster.size(), (24, 20));
    let rgba = raster.rgba();
    assert!(near(&image::Rgba(rgba[..4].try_into().unwrap()), [255, 0, 0]));
    assert!(rgba[3].abs_diff(128) <= 1);
}

#[test]
fn design_materials_sample_the_artwork_but_leave_corners_and_content_sharp() {
    let shot = |css: &str| capture_or_skip(material_frame(css), &opts(None, 1.));
    let Some(capture) = shot("-sheet-material:vibrancy-sidebar") else { return };
    let light = decode(&capture);
    assert_eq!(light.dimensions(), (168, 112));
    assert!(near(light.get_pixel(17, 17), [16, 32, 96]), "the rounded corner still shows the stage");
    for x in [76, 91] {
        assert!(near(light.get_pixel(x, 50), [0, 255, 0]), "a child is never blurred into its backdrop");
    }
    let Some(dark) = shot("-sheet-material:vibrancy-sidebar dark") else { return };
    let dark = decode(&dark);
    assert!(light.get_pixel(55, 55)[0].saturating_sub(dark.get_pixel(55, 55)[0]) > 30);
    if !capture.gpu_limited {
        // The red and blue halves meet under the pane. A solid tint would retain
        // their hard seam, a background blur softens it in both directions.
        let a = light.get_pixel(83, 36);
        let b = light.get_pixel(84, 36);
        assert!(a[0].abs_diff(b[0]) < 12 && a[2].abs_diff(b[2]) < 12, "{a:?} {b:?}");
        assert!(light.get_pixel(50, 56)[0] < light.get_pixel(118, 56)[0]);
    }
}

fn material_frame(css: &str) -> Document {
    let markup = format!("<main style='position:relative;width:168px;height:112px;background:#102060'>\
        <div style='position:absolute;left:84px;top:0;width:84px;height:112px;background:#ec3020'></div>\
        <div style='position:absolute;left:23px;top:0;width:4px;height:112px;background:white'></div>\
        <aside style='position:absolute;left:16px;top:16px;width:136px;height:80px;border-radius:24px;{css}'>\
        <div style='position:absolute;left:60px;top:28px;width:16px;height:16px;background:#0f0'></div></aside></main>");
    let empty = Document::empty("material", "Material", 0.);
    let plan = empty.import_html(&markup, sheet_model::html::Target::Append { parent: None }).expect("import");
    empty.apply(&sheet_model::Transaction::new("Material", plan.operations)).expect("apply").document
}

#[test]
fn design_materials_svg_reports_which_backdrop_effect_was_omitted() {
    for (css, expected) in [
        ("backdrop-filter:blur(4px)", "Backdrop blur was left out"),
        ("backdrop-filter:brightness(.5)", "Backdrop color filters were left out"),
        ("-sheet-material:liquid-glass", "Native materials retain their tint"),
    ] {
        let export = crate::vector::svg(Arc::new(material_frame(css)), &opts(None, 1.)).expect("SVG");
        assert!(export.notes.iter().any(|n| n.starts_with(expected)), "{css}: {:?}", export.notes);
    }
}

#[test]
fn design_materials_shaders_validate_as_webgpu_wgsl() {
    for source in [
        crate::glass::shader_source(false),
        crate::glass::shader_source(true),
        format!("{}{}", rune::ELEMENT_SHADER_PRELUDE_WGSL, crate::paint::effect::SUBTREE),
    ] {
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module).expect("WebGPU filter shader");
    }
}

#[test]
fn design_materials_color_only_backdrops_keep_sharp_edges_and_foreground() {
    for scale in [1, 2] {
        let doc = material_frame("backdrop-filter:brightness(.5)");
        let Some(shot) = capture_or_skip(doc, &opts(None, scale as f32)) else { return };
        if shot.gpu_limited { return; }
        let image = decode(&shot);
        for (x, y, expected) in [(17, 17, [16, 32, 96]), (83, 36, [8, 16, 48]), (84, 36, [118, 24, 16]), (80, 50, [0, 255, 0])] {
            let pixel = image.get_pixel(x * scale, y * scale);
            assert!(near(pixel, expected), "{scale}x ({x}, {y}): {pixel:?}");
        }
    }
}

#[test]
fn design_materials_composite_color_runs_at_element_opacity_once() {
    let doc = Document::empty("translucent", "Tint", 0.);
    let html = "<main style='position:relative;width:160px;height:60px;background:#ccc'>\
        <div style='position:absolute;left:8px;top:8px;width:40px;height:40px;opacity:.5;backdrop-filter:brightness(.5) brightness(.5)'></div>\
        <div style='position:absolute;left:56px;top:8px;width:40px;height:40px;opacity:.5;backdrop-filter:brightness(2) brightness(.5)'></div>\
        <div style='position:absolute;left:104px;top:8px;width:40px;height:40px;opacity:.5;backdrop-filter:brightness(2) invert(1) brightness(.5)'></div></main>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&sheet_model::Transaction::new("Tint", plan.operations)).expect("apply").document;
    let Some(shot) = capture_or_skip(doc, &opts(None, 1.)) else { return };
    if shot.gpu_limited { return; }
    let image = decode(&shot);
    // At 50% opacity, mix the original 204 with 51, 127.5 (clamped before
    // the second brightness), or 0 (invert the clamped white).
    for (x, expected) in [(28, 128), (76, 166), (124, 102)] {
        let pixel = image.get_pixel(x, 28);
        assert!(near(pixel, [expected; 3]), "x={x}: {pixel:?}");
    }
}

#[test]
fn design_materials_filter_the_original_backdrop_before_applying_element_opacity() {
    // On flat #ccc (204), each blur leaves the input unchanged. The two
    // brightness steps give 51, or 127.5 after clamping an initial doubling.
    let cases = [
        ("brightness(.5) blur(4px) brightness(.5)", 128),
        ("brightness(2) blur(4px) brightness(.5)", 166),
        ("brightness(2) blur(4px) invert(1) brightness(.5)", 102),
        ("blur(3px) brightness(.5) blur(2px) brightness(.5)", 128),
        ("blur(4px) brightness(2) brightness(.5)", 166),
    ];
    let mut html = String::from("<main style='position:relative;width:500px;height:100px;background:#ccc'>");
    for (i, (filter, _)) in cases.iter().enumerate() {
        html.push_str(&format!("<div style='position:absolute;left:{}px;top:8px;width:84px;height:84px;opacity:.5;backdrop-filter:{filter}'></div>", 100 * i + 8));
    }
    html.push_str("</main>");
    let doc = Document::empty("opacity", "Opacity", 0.);
    let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&sheet_model::Transaction::new("Filters", plan.operations)).expect("apply").document;
    for scale in [1, 2] {
        let Some(shot) = capture_or_skip(doc.clone(), &opts(None, scale as f32)) else { return };
        if shot.gpu_limited { return eprintln!("skipping mixed backdrop filters on the CPU renderer"); }
        let image = decode(&shot);
        for (i, (filter, expected)) in cases.iter().enumerate() {
            let pixel = image.get_pixel((100 * i as u32 + 50) * scale, 50 * scale);
            assert!(near(pixel, [*expected; 3]), "{filter} at {scale}×: {pixel:?}, expected {expected}");
        }
    }
}

#[test]
fn design_materials_filter_neighbors_outside_the_box_without_painting_over_them() {
    let doc = Document::empty("edge", "Backdrop edge", 0.);
    let html = "<main style='position:relative;width:200px;height:110px;background:#c0c0c0'>\
        <div style='position:absolute;width:72px;height:110px;left:0;top:0;background:#404040'></div>\
        <div style='position:absolute;left:72px;top:12px;width:100px;height:82px;opacity:.5;\
            backdrop-filter:brightness(2) blur(4px) brightness(.5)'>\
            <div style='position:absolute;left:48px;top:20px;width:20px;height:20px;background:lime'></div>\
            <div style='position:absolute;left:72px;top:20px;width:20px;height:20px;background:#00ff0080'></div>\
        </div></main>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&sheet_model::Transaction::new("Filter", plan.operations)).expect("apply").document;
    for scale in [1, 2] {
        let Some(shot) = capture_or_skip(doc.clone(), &opts(None, scale as f32)) else { return };
        if shot.gpu_limited { return eprintln!("skipping layered filters on the CPU renderer"); }
        let image = decode(&shot);
        assert!(near(image.get_pixel(72 * scale - 1, 50 * scale), [64; 3]));
        assert!(near(image.get_pixel(173 * scale, 50 * scale), [192; 3]));
        let sigma = (4 * scale) as f64;
        // Evaluate the step edge independently. Its left half doubles to
        // 128, the right half clamps to 255 before Gaussian filtering.
        for offset in [0, 1, 4, 8, 24] {
            let (mut value, mut total) = (0., 0.);
            for dx in -32..=32 {
                let weight = (-0.5 * (dx as f64 / sigma).powi(2)).exp();
                value += weight * if dx + offset * (scale as i32) < 0 { 128. } else { 255. };
                total += weight;
            }
            let expected = (0.5 * 192. + 0.25 * value / total).round() as u8;
            let pixel = image.get_pixel((72 + offset as u32) * scale, 50 * scale);
            assert!(pixel.0[..3].iter().all(|c| c.abs_diff(expected) <= 3), "{scale}x offset={offset}: {pixel:?}, expected {expected}");
        }
        let child = image.get_pixel(130 * scale, 42 * scale);
        assert!(near(child, [96, 224, 96]), "opaque foreground fades once with the box: {child:?}");
        let translucent = image.get_pixel(154 * scale, 42 * scale);
        assert!(near(translucent, [128, 192, 128]), "translucent foreground fades once: {translucent:?}");
    }
}

#[test]
fn design_materials_fade_the_finished_surface_and_children_together() {
    let shot = |css: &str| capture_or_skip(material_frame(css), &opts(None, 1.));
    let Some(clear) = shot("opacity:0") else { return };
    if clear.gpu_limited { return eprintln!("skipping material opacity: CPU-only capture"); }
    let clear = decode(&clear);
    for kind in ["vibrancy-sidebar", "liquid-glass-clear"] {
        let css = format!("-sheet-material:{kind};backdrop-filter:brightness(.5) blur(4px) brightness(.5) saturate(1)");
        let full = decode(&shot(&css).expect("opaque panel"));
        let half = decode(&shot(&format!("{css};opacity:.5")).expect("half-opacity panel"));
        for (x, y) in [(50, 36), (118, 36), (76, 50), (86, 50), (84, 36), (20, 50)] {
            let shown = full.get_pixel(x, y);
            let original = clear.get_pixel(x, y);
            let expected = std::array::from_fn(|i| ((shown[i] as u16 + original[i] as u16) / 2) as u8);
            let pixel = half.get_pixel(x, y);
            assert!(near(pixel, expected), "{kind} ({x},{y}) got {pixel:?}, expected {expected:?}");
        }
    }
}

#[test]
fn design_materials_blend_a_mixed_chain_in_premultiplied_space() {
    let doc = Document::empty("alpha", "Alpha", 0.);
    let html = "<main style='position:relative;width:120px;height:60px;background:#a0402080'>\
        <div style='position:absolute;inset:10px;opacity:.5;backdrop-filter:opacity(.5) brightness(.5) blur(2px) brightness(.5)'></div></main>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let root = plan.roots[0].clone();
    let doc = doc.apply(&sheet_model::Transaction::new("Filter", plan.operations)).expect("apply").document;
    let Some(shot) = capture_or_skip(doc, &opts(Some(&root), 1.)) else { return };
    if shot.gpu_limited { return eprintln!("skipping translucent backdrop on the CPU renderer"); }
    let image = decode(&shot);
    let p = image.get_pixel(60, 30);
    assert!(near(p, [120, 48, 24]) && p[3].abs_diff(96) <= 1, "{p:?}");
}

#[test]
fn design_materials_keep_intermediate_clamps_in_long_color_runs() {
    let doc = Document::empty("translucent", "Tint", 0.);
    let html = format!("<main style='position:relative;width:80px;height:60px;background:#ccc'>\
        <div style='position:absolute;inset:8px;opacity:.5;backdrop-filter:{}brightness(.25)'></div></main>",
        "brightness(2) ".repeat(70));
    let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&sheet_model::Transaction::new("Tint", plan.operations)).expect("apply").document;
    let Some(shot) = capture_or_skip(doc, &opts(None, 1.)) else { return };
    if shot.gpu_limited { return; }
    // Every doubling clamps to white. The final quarter brightness gives 64,
    // mixed once at 50% opacity with the original 204.
    let image = decode(&shot);
    let pixel = image.get_pixel(40, 30);
    assert!(near(pixel, [134; 3]), "{pixel:?}");
}

#[test]
fn design_materials_filter_straight_color_and_alpha_once_in_layer_exports() {
    let doc = Document::empty("translucent", "Tint", 0.);
    let html = "<main style='position:relative;width:120px;height:60px;background:#a0402080'>\
        <div style='position:absolute;inset:10px;backdrop-filter:brightness(.5) opacity(.5)'></div></main>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let root = plan.roots[0].clone();
    let doc = doc.apply(&sheet_model::Transaction::new("Tint", plan.operations)).expect("apply").document;
    let Some(shot) = capture_or_skip(doc, &opts(Some(&root), 1.)) else { return };
    if shot.gpu_limited { return; }
    let image = decode(&shot);
    let original = image.get_pixel(4, 4);
    assert!(near(original, [160, 64, 32]) && original[3].abs_diff(128) <= 1, "{original:?}");
    let filtered = image.get_pixel(60, 30);
    assert!(near(filtered, [80, 32, 16]) && filtered[3].abs_diff(64) <= 1, "{filtered:?}");
}

#[test]
fn design_materials_apply_brightness_under_a_zero_blur_lens() {
    let panel = "-sheet-material:liquid-glass-clear;backdrop-filter:blur(0px)";
    let Some(light) = capture_or_skip(material_frame(panel), &opts(None, 1.)) else { return };
    let Some(dark) = capture_or_skip(material_frame(&format!("{panel} brightness(.5)")), &opts(None, 1.)) else { return };
    if light.gpu_limited || dark.gpu_limited { return; }
    let (light, dark) = (decode(&light), decode(&dark));
    let red = |pane: &image::RgbaImage, x| i32::from(pane.get_pixel(x, 36)[0]);
    assert!(red(&light, 84) > red(&dark, 84) + 60);
    assert!(red(&dark, 84) > red(&dark, 83) + 70);
    assert!(near(dark.get_pixel(80, 50), [0, 255, 0]));
    assert!(near(dark.get_pixel(17, 17), [16, 32, 96]));
}

#[test]
fn design_materials_clamp_brightness_before_an_authored_later_blur() {
    let panel = |filter| material_frame(&format!("-sheet-material:vibrancy;backdrop-filter:{filter} saturate(1)"));
    let Some(first) = capture_or_skip(panel("brightness(2) blur(4px)"), &opts(None, 1.)) else { return };
    let Some(last) = capture_or_skip(panel("blur(4px) brightness(2)"), &opts(None, 1.)) else { return };
    if first.gpu_limited || last.gpu_limited { return; }
    let red = |c: &Captured| i32::from(decode(c).get_pixel(83, 36)[0]);
    let (first, last) = (red(&first), red(&last));
    assert!(last > first + 30, "brightness before blur: {first}, after blur: {last}");
}

#[test]
fn design_materials_refract_a_stripe_inside_the_glass_only() {
    let doc = material_frame("-sheet-material:liquid-glass-clear;backdrop-filter:blur(0px)");
    let Some(shot) = capture_or_skip(doc, &opts(None, 1.)) else { return };
    let image = decode(&shot);
    assert!(near(image.get_pixel(25, 8), [255, 255, 255]));
    assert!(near(image.get_pixel(17, 17), [16, 32, 96]));
    assert!(near(image.get_pixel(76, 50), [0, 255, 0]));
    if shot.gpu_limited { return; }
    // At the left bevel the lens samples further into the box. Find the
    // refracted white stripe well away from the single-pixel specular edge.
    let stripe = (19..23).map(|x| image.get_pixel(x, 56)[1]).max().expect("stripe");
    assert!(stripe > 148, "the glass must displace the stripe, brightest green was {stripe}");
    assert!(image.get_pixel(20, 8)[1] < 48);
}

#[test]
fn design_materials_keep_an_isolated_glass_export_transparent_at_retina_scale() {
    let doc = Document::empty("glass", "Toolbar", 0.);
    let html = "<aside style='position:relative;width:136px;height:80px;border-radius:24px;-sheet-material:liquid-glass'>\
        <div style='position:absolute;left:60px;top:28px;width:16px;height:16px;background:#0f0'></div></aside>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let pane = plan.roots[0].clone();
    let doc = doc.apply(&sheet_model::Transaction::new("Toolbar", plan.operations)).expect("apply").document;
    let Some(shot) = capture_or_skip(doc, &opts(Some(&pane), 2.)) else { return };
    let image = decode(&shot);
    assert_eq!(image.dimensions(), (272, 160));
    assert_eq!(image.get_pixel(2, 2)[3], 0);
    let tint = image.get_pixel(70, 80);
    assert!(near(tint, [255, 255, 255]) && tint[3].abs_diff(58) < 3, "{tint:?}");
    assert_eq!(image.get_pixel(128, 64).0, [0, 255, 0, 255]);
}

#[test]
fn design_materials_frost_on_a_gpu_with_automatic_blur_disabled() {
    check_material_frost(false);
}

#[test]
fn design_materials_frost_without_storage_buffers() {
    check_material_frost(true);
}

fn check_material_frost(without_storage: bool) {
    struct WebGlLimits;
    impl<S: 'static> rune::compose::Compositor<S> for WebGlLimits {
        fn animating(&self) -> bool { false }
        fn render(&mut self, frame: &mut rune::compose::Frame<'_, S>) {
            let limits = rune::wgpu::Limits::downlevel_webgl2_defaults();
            assert_eq!(limits.max_storage_buffers_per_shader_stage, 0);
            assert!(rune_fx::fx_support(&limits).is_err());
            crate::glass::GlassCompositor::default().render_with_limits(frame, &limits);
        }
    }
    let gpu = match capture::gpu() {
        Ok(gpu) => gpu,
        Err(e) if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() => return eprintln!("skipping material frost: no GPU ({e})"),
        Err(e) => panic!("gpu: {e}"),
    };
    if sheet_shaders::gpu::is_warp(&gpu) { return eprintln!("skipping material frost: captures on WARP use CPU painting"); }
    let panel_with = |css: &str| {
        let doc = material_frame(css);
        let (styled, layout) = lay_out(&doc, &None, no_images());
        let paint = Paint { blur_allowed: false, doc: &doc, styled: &styled, layout: &layout,
            media: &NoMedia, images: no_images(), skip: None, scale: 1. };
        let root = layout.boxes[0].children[0];
        let [x, y, w, h] = layout.boxes[root].rect;
        let view = rune::el().size(w, h).child(paint.boxed(root, [x, y], &|_| None).expect("frame"));
        let mut rt = rune::Runtime::new(view, |view, _| view.clone(), (168., 112.), rune::Env::new(false, 1.));
        rt.set_blur_policy(rune::BlurPolicy::Disabled);
        let pixels = if without_storage {
            capture::draw_gpu_pixels_with(&gpu, 168, 112, &mut rt, WebGlLimits)
        } else {
            capture::draw_gpu_pixels(&gpu, 168, 112, &mut rt)
        }.expect("GPU frost");
        image::RgbaImage::from_raw(168, 112, pixels).expect("an RGBA frame")
    };
    let draw = |filter: &str| panel_with(&format!("-sheet-material:vibrancy-sidebar;backdrop-filter:blur(36px) {filter}"));
    let pane = draw("saturate(1.8)");
    let almost = draw("saturate(1.79)");
    let gray = draw("saturate(0)");
    let mut difference = 0;
    for x in 44..124 {
        let a = pane.get_pixel(x, 36);
        let b = almost.get_pixel(x, 36);
        let c = gray.get_pixel(x, 36);
        for i in 0..3 {
            assert!(a[i].abs_diff(b[i]) <= 3, "saturation jumped at x={x}: {a:?} {b:?}");
            difference = difference.max(a[i].abs_diff(c[i]));
        }
    }
    assert!(difference > 15, "saturation must affect the blurred artwork");
    assert!(near(pane.get_pixel(17, 17), [16, 32, 96]), "{:?}", pane.get_pixel(17, 17));
    assert!(near(pane.get_pixel(76, 50), [0, 255, 0]));
    let red = |x| pane.get_pixel(x, 36)[0];
    assert!(red(83).abs_diff(red(84)) < 12, "the GPU should soften the seam: {} to {}", red(83), red(84));
    assert!(red(50) < red(118), "the panel should pick up the artwork");
    // The identity saturation produces no color slot. Frost must still run
    // on its own and respect different corner radii.
    let panel = draw("saturate(1);border-radius:24px 0 0 24px");
    assert!(panel.get_pixel(83, 36)[0].abs_diff(panel.get_pixel(84, 36)[0]) < 12);
    assert!(near(panel.get_pixel(17, 17), [16, 32, 96]));
    assert!(!near(panel.get_pixel(150, 17), [236, 48, 32]));

    // Cross both sides of the WebGL uniform limit and then overflow twice.
    // Every channel saturates before the last multiplication by .25. The
    // result (64) is then mixed once with the blue or red backdrop.
    for n in [337, 339, 680] {
        let panel = panel_with(&format!("opacity:.5;backdrop-filter:{}brightness(.25)", "brightness(2) ".repeat(n)));
        for (x, expected) in [(50, [40, 48, 80]), (118, [150, 56, 48])] {
            let pixel = panel.get_pixel(x, 36);
            assert!(near(pixel, expected), "{n} doublings, without_storage={without_storage}: {pixel:?}");
        }
    }
}

#[test]
fn design_materials_retain_a_translucent_tint_and_content_in_software() {
    let doc = material_frame("background:white;-sheet-material:liquid-glass");
    let scene = capture::scene(Arc::new(doc), &opts(None, 1.), true).expect("scene");
    let (shot, ()) = capture::draw_with(Err(CaptureError::Gpu("no adapter".into())), scene, 1., ImageFormat::Png, false, |_, _| ())
        .expect("software fallback");
    assert!(shot.approximate, "missing refraction should be reported");
    let image = decode(&shot);
    assert!(near(image.get_pixel(76, 50), [0, 255, 0]));
    let under = image.get_pixel(50, 55);
    assert!(under[0] > 45 && under[0] < 240 && under[2] > under[0], "{under:?}");
}

#[test]
fn box_pixels_blurs_the_stage_around_a_box_as_the_canvas_does() {
    let empty = Document::empty("glass", "Glass", 0.0);
    let markup = "<div style='position:absolute;left:0;top:0;width:520px;height:400px;background:#111'></div>\
        <main style='position:absolute;left:80px;top:80px;width:360px;height:230px;background:#fff;overflow:hidden'>\
        <aside style='position:absolute;left:16px;top:16px;right:16px;bottom:16px;backdrop-filter:blur(16px)'></aside></main>";
    let plan = empty.import_html(markup, sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = empty.apply(&sheet_model::Transaction::new("Glass", plan.operations)).unwrap().document;
    let (styled, layout) = lay_out(&doc, &None, no_images());
    let root = layout.boxes[0].children[1];
    let stage = rune::color::hex("#111111").unwrap();
    let raster = capture::box_pixels(&doc, &styled, &layout, no_images(), root, stage, rune::Env::new(false, 1.0));
    let Some(raster) = raster else {
        assert!(std::env::var_os("RUNE_ALLOW_NO_GPU").is_some(), "expected a GPU raster");
        return;
    };
    let Some(shot) = capture_or_skip(doc, &CaptureOptions { width: 520.0, ..opts(None, 1.0) }) else { return };
    let page = image::load_from_memory(&shot.bytes).unwrap().into_rgba8();
    assert_eq!(raster.size(), (360, 230));
    assert!(page.get_pixel(98, 195).0[0] < 240, "the glass picks up the dark stage");
    let worst = raster.rgba().chunks_exact(4).enumerate().map(|(i, px)| {
        let live = page.get_pixel(80 + i as u32 % 360, 80 + i as u32 / 360).0;
        px.iter().zip(live).map(|(a, b)| a.abs_diff(b)).max().unwrap()
    }).max();
    assert!(worst.is_some_and(|worst| worst <= 3), "raster and canvas differ by {worst:?}");
}

/// GPU tests skip on machines without an adapter, as Rune's own do.
fn capture_or_skip(doc: Document, o: &CaptureOptions<'_>) -> Option<Captured> {
    match capture(Arc::new(doc), o) {
        Ok(c) => Some(c),
        Err(CaptureError::Gpu(e)) if std::env::var("RUNE_ALLOW_NO_GPU").is_ok() => {
            eprintln!("skipping: no GPU ({e})");
            None
        }
        Err(e) => panic!("capture: {e}"),
    }
}

fn thumbnail_or_skip(sample: Document, size: (f32, f32)) -> Option<Vec<u8>> {
    let (styled, layout) = lay_out(&sample, &None, no_images());
    match thumbnail(Arc::new(sample), styled, layout, size, 8.0, 1.0, no_images()) {
        Ok(Some(px)) => Some(px.rgba()),
        Ok(None) => panic!("expected visible artwork"),
        Err(CaptureError::Gpu(_)) if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() => None,
        Err(e) => panic!("thumbnail: {e}"),
    }
}

#[test]
fn half_point_rule_occupies_one_device_pixel_at_double_scale() {
    let base = Document::empty("d", "D", 0.);
    let html = "<main style='position:absolute;width:24px;height:16px;background:white'>\
        <div style='position:absolute;left:10.5px;top:2px;width:0.5px;height:12px;background:black'></div></main>";
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let page = base.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
    let Some(c) = capture_or_skip(page, &opts(Some(&plan.roots[0]), 2.)) else { return };
    let image = decode(&c);
    assert!(near(image.get_pixel(20, 12), [255; 3]));
    assert!(near(image.get_pixel(21, 12), [0; 3]));
    assert!(near(image.get_pixel(22, 12), [255; 3]));
}

#[test]
fn thumbnails_focus_a_separate_frame_but_keep_overlapping_layers_together() {
    let size = (100.0, 60.0);
    let mut page = doc();
    let mut sibling = page.element("f").expect("frame").clone();
    sibling.id = "second".into();
    sibling.order = 3.0;
    sibling.styles.insert("left".into(), "800px".into());
    page.roots.push(sibling.id.clone());
    page.nodes.insert(sibling.id.clone(), sheet_model::Node::Element(sibling.clone()));
    let Some(cover) = thumbnail_or_skip(page.clone(), size) else { return };
    assert_eq!(&cover[..4], &[0, 0, 255, 255]);
    assert_eq!(&cover[cover.len() - 4..], &[255, 0, 0, 255]);

    sibling.id = "overlay".into();
    sibling.styles.insert("left".into(), "130px".into());
    sibling.styles.insert("background".into(), "lime".into());
    page.roots.push(sibling.id.clone());
    page.nodes.insert(sibling.id.clone(), sheet_model::Node::Element(sibling));
    let overview = thumbnail_or_skip(page, size).expect("overlapping artwork");
    assert_eq!(overview[3], 0, "the wider page is fitted with margins");
    assert!(overview.chunks_exact(4).any(|p| p == [0, 255, 0, 255]), "overlay remains visible");
}

#[test]
fn independent_draws_read_back_their_own_pixels() {
    let Some(page) = capture_or_skip(doc(), &opts(None, 1.0)) else { return };
    let page = decode(&page);
    assert_eq!(page.dimensions(), (200, 120));
    assert!(near(page.get_pixel(150, 100), [255, 0, 0]));
    assert!(near(page.get_pixel(10, 10), [0, 0, 255]));
    let colors = [[17, 48, 244], [190, 90, 45]];
    let start = std::sync::Barrier::new(colors.len());
    std::thread::scope(|threads| {
        for color in colors {
            let start = &start;
            threads.spawn(move || {
                let mut sample = doc();
                let Some(sheet_model::Node::Element(node)) = sample.nodes.get_mut("b") else { panic!("box") };
                node.styles.insert("background".into(), format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2]));
                start.wait();
                let shot = capture(Arc::new(sample), &opts(Some("b"), 1.0)).expect("concurrent capture");
                let image = decode(&shot);
                assert_eq!(image.dimensions(), (40, 40));
                assert!(image.pixels().all(|pixel| near(pixel, color)));
            });
        }
    });
}

/// A machine with no adapter draws a capture with Rune's software painter, as its windows draw
/// themselves, so the page comes out as the image the adapter would have drawn.
#[test]
fn a_page_captures_without_an_adapter_by_painting_on_the_cpu() {
    let page = capture::scene(Arc::new(doc()), &opts(None, 1.0), true).expect("scene");
    let (shot, ()) = capture::draw_with(Err(CaptureError::Gpu("no adapter".into())), page, 1.0, ImageFormat::Png, false, |_, _| ())
        .expect("the software painter draws the page");
    assert_eq!(&shot.bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert!(!shot.approximate, "flat boxes need no GPU");
    let page = decode(&shot);
    assert_eq!(page.dimensions(), (200, 120));
    assert!(near(page.get_pixel(150, 100), [255, 0, 0]));
    assert!(near(page.get_pixel(10, 10), [0, 0, 255]));
    let mut colors: Vec<[u8; 4]> = page.pixels().map(|p| p.0).collect();
    colors.sort_unstable();
    colors.dedup();
    assert_eq!(colors.len(), 2, "two flat boxes, and nothing guessed at: {colors:?}");
}

/// A GPU can disappear mid-capture, as when its driver resets.
#[test]
fn a_capture_whose_gpu_is_lost_is_painted_on_the_cpu() {
    if sheet_shaders::gpu::cpu_only() { return; }
    let gpu = match sheet_shaders::gpu::offscreen_gpu() {
        Ok(gpu) => Arc::new(gpu),
        Err(e) if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() => return eprintln!("skipping: no GPU ({e})"),
        Err(e) => panic!("gpu: {e}"),
    };
    gpu.device.destroy();
    let page = capture::scene(Arc::new(doc()), &opts(None, 1.0), true).expect("scene");
    let (shot, ()) = capture::draw_with(Ok(gpu), page, 1.0, ImageFormat::Png, false, |_, _| ())
        .expect("the software painter draws the page");
    let page = decode(&shot);
    assert_eq!(page.dimensions(), (200, 120));
    assert!(near(page.get_pixel(150, 100), [255, 0, 0]));
    assert!(near(page.get_pixel(10, 10), [0, 0, 255]));
}

/// A blurred layer is a GPU effect Rune lets a frame drop; without an adapter the capture paints
/// it unblurred, as a window without one shows it, instead of failing.
#[test]
fn a_capture_without_an_adapter_paints_a_blurred_layer_degraded_instead_of_failing() {
    let mut blurred = doc();
    let Some(sheet_model::Node::Element(frame)) = blurred.nodes.get_mut("f") else { panic!("frame") };
    frame.styles.insert("filter".into(), "blur(8px)".into());
    let page = capture::scene(Arc::new(blurred), &opts(None, 1.0), true).expect("scene");
    let (shot, ()) = capture::draw_with(Err(CaptureError::Gpu("no adapter".into())), page, 1.0, ImageFormat::Png, false, |_, _| ())
        .expect("the software painter draws the blurred page");
    assert!(shot.approximate, "the missing blur is reported");
    let page = decode(&shot);
    assert_eq!(page.dimensions(), (200, 120));
    assert!(near(page.get_pixel(150, 100), [255, 0, 0]), "the blurred frame keeps its colour");
}

/// `doc()` with `id` drawn by a shader.
pub(crate) fn shader_doc(id: &str) -> Document {
    let mut d = doc();
    let Some(sheet_model::Node::Element(frame)) = d.nodes.get_mut(id) else { panic!("frame") };
    frame.attributes.insert(sheet_shaders::NAME_ATTRIBUTE.into(), sheet_shaders::all()[0].name.clone());
    d
}

/// `d` with one more inline style on `f`.
pub(crate) fn styled_frame(mut d: Document, name: &str, value: &str) -> Document {
    let Some(sheet_model::Node::Element(frame)) = d.nodes.get_mut("f") else { panic!("frame") };
    frame.styles.insert(name.into(), value.into());
    d
}

#[test]
fn a_capture_without_an_adapter_reports_missing_transforms_and_shaders() {
    for (name, sample, approximate) in [
        ("skew", styled_frame(doc(), "transform", "skewX(20deg)"), true),
        ("shader", shader_doc("f"), true),
        ("invisible shader", styled_frame(shader_doc("f"), "visibility", "hidden"), false),
        ("transparent shader", styled_frame(shader_doc("f"), "opacity", "0"), false),
        ("shader in a transparent frame", styled_frame(shader_doc("b"), "opacity", "0"), false),
    ] {
        let page = capture::scene(Arc::new(sample), &opts(None, 1.0), true).expect("scene");
        let (shot, ()) = capture::draw_with(Err(CaptureError::Gpu("no adapter".into())), page, 1.0, ImageFormat::Png, false, |_, _| ())
            .expect("the software painter draws the page");
        assert_eq!(shot.approximate, approximate, "{name}");
    }
}

#[test]
fn rotated_images_keep_their_upright_layout_size_when_decoded_at_a_smaller_scale() {
    use image::ImageEncoder;
    let mut png = Vec::new();
    let mut encoder = image::codecs::png::PngEncoder::new(&mut png);
    let rotate_90 = b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    encoder.set_exif_metadata(rotate_90.to_vec()).expect("orientation");
    encoder.write_image(&vec![255; 9216 * 36 * 4], 9216, 36, image::ExtendedColorType::Rgba8).expect("png");
    let store = Images::new(Arc::new(move |_| Some(png.clone())), true);
    let snapshot = store.inline_local();
    let (pixels, size) = snapshot.get("asset:portrait").expect("portrait on the first frame");
    assert_eq!(size, (36.0, 9216.0));
    assert_eq!(pixels.size(), (16, 4096));
    assert_eq!(store.get("asset:portrait").expect("shared cache").1, size);
    assert_eq!(snapshot.thumb("asset:portrait", 512).expect("preview").size(), (2, 512));
}

#[test]
fn asset_thumbnails_ignore_colors_hidden_in_transparent_pixels() {
    let mut png = std::io::Cursor::new(Vec::new());
    let image = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 0]).expect("pixels");
    image.write_to(&mut png, image::ImageFormat::Png).expect("png");
    let store = Images::new(Arc::new(move |_| Some(png.get_ref().clone())), false);
    let thumb = store.thumb("asset:edge", 1).expect("thumbnail");
    assert_eq!(thumb.rgba(), [255, 0, 0, 128]);
    assert_eq!(store.get("asset:edge").expect("original").0.size(), (2, 1));
}

#[test]
fn concurrent_image_misses_share_one_decode_until_retry() {
    use std::sync::{Barrier, atomic::{AtomicUsize, Ordering}, mpsc};
    let calls = Arc::new(AtomicUsize::new(0));
    let reads = calls.clone();
    let store = Images::new(Arc::new(move |_| {
        reads.fetch_add(1, Ordering::Relaxed);
        None
    }), true);
    let (ready, rx) = mpsc::channel();
    store.on_ready(move || { let _ = ready.send(()); });
    const READERS: usize = 2;
    let start = Barrier::new(READERS);
    std::thread::scope(|threads| {
        for _ in 0..READERS {
            threads.spawn(|| {
                start.wait();
                assert!(store.get("asset:missing").is_none());
            });
        }
    });
    rx.recv_timeout(std::time::Duration::from_secs(5)).expect("image resolved");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(store.generation(), 1);
    assert!(store.error("asset:missing").is_some());
    assert!(rx.try_recv().is_err());

    store.retry_failed();
    assert!(store.get("asset:missing").is_none());
    rx.recv_timeout(std::time::Duration::from_secs(5)).expect("retry resolved");
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[test]
fn nested_container_queries_use_resolved_sizes_and_container_font_units() {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "outer":{"kind":"element","id":"outer","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"1000px","height":"500px","container":"parent / size"}},
        "inner":{"kind":"element","id":"inner","parentId":"outer","order":1,"namespace":"html","tag":"div","attributes":{"class":"inner"},"styles":{"container":"child / size","container-type":"inline-size !important","box-sizing":"border-box","padding":"0 10%","border":"20px none","font-size":"32px"}},
        "leaf":{"kind":"element","id":"leaf","parentId":"inner","order":1,"namespace":"html","tag":"div","attributes":{"class":"leaf"},"styles":{"width":"10px","height":"10px"}}
      },
      "roots":["outer"],
      "stylesheets":{"s":{"id":"s","name":"Main","order":1,"ruleOrder":["init","grow","match","em","axis"],"rules":{
        "init":{"id":"init","selector":".inner","declarations":{"width":"300px"},"conditions":[],"order":1},
        "grow":{"id":"grow","selector":".inner","declarations":{"width":"600px"},"conditions":[{"kind":"container","query":"parent (width >= 800px)"}],"order":2},
        "match":{"id":"match","selector":".leaf","declarations":{"width":"250px !important"},"conditions":[{"kind":"container","query":"child (width >= 400px) and (width < 450px)"}],"order":3},
        "em":{"id":"em","selector":".leaf","declarations":{"width":"300px !important"},"conditions":[{"kind":"container","query":"child (width >= 15em)"}],"order":4},
        "axis":{"id":"axis","selector":".leaf","declarations":{"width":"350px !important"},"conditions":[{"kind":"container","query":"not (height >= 400px)"}],"order":5}
      }}},
      "stylesheetOrder":["s"],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    let doc = Document::parse(json).expect("container query fixture");
    let viewport = (1440.0, 900.0);
    let (styled, layout) = lay_out_in(&doc, &None, viewport, no_images());
    let sizes = container_sizes(&styled, &layout);
    assert_eq!(sizes["inner"].0, 400.0);
    assert_eq!(layout.boxes[layout.by_node["leaf"]].rect[2], 250.0);
    let ids = ["leaf".to_owned()].into_iter().collect();
    let captured = StyledTree::matched_declarations(&doc, &None, Env { viewport }, &ids, &sizes);
    assert_eq!(captured["leaf"]["width"], "250px !important");
}

#[test]
fn intrinsic_text_width_fits_in_layout_review_and_raster_at_both_scales() {
    use sheet_layout::{Content, Host};
    let doc = Document::empty("text", "Boundary", 0.);
    let cases = [
        ("IBM Plex Mono", "", "RADIO HALL", 1),
        ("IBM Plex Mono", "width:84px", "FRI 18 DEC", 1),
        ("IBM Plex Mono", "width:84.0001px", "RADIO HALL", 1),
        ("IBM Plex Mono", "width:84.01px", "RADIO HALL", 1),
        ("IBM Plex Mono", "width:84.5px", "RADIO HALL", 1),
        ("IBM Plex Mono", "width:83px", "RADIO HALL", 2),
        ("IBM Plex Mono", "width:83.75px", "FRI 18 DEC", 2),
        ("IBM Plex Mono", "width:83.99px", "RADIO HALL", 2),
        ("IBM Plex Mono", "width:83px;white-space:nowrap", "RADIO HALL", 1),
        ("Geist Mono", "", "RADIO HALL", 1),
        ("IBM Plex Mono", "width:84px", "RADIO <span style='font-weight:700'>HALL</span>", 1),
        ("IBM Plex Mono", "width:88px", "RADIO <span style='padding:0 2px'>HALL</span>", 1),
    ];
    let rows = cases.iter().enumerate().map(|(i, (family, width, text, _))| {
        format!("<div style='display:flex;align-items:center;position:absolute;left:0;top:{}px;width:160px'><div style='font:500 14px/20px {family};{width}'>{text}</div></div>", i * 48)
    }).collect::<String>();
    let html = format!("<div style='width:160px;height:{}px;color:black;background:white'>{rows}</div>", cases.len() * 48);
    let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&sheet_model::Transaction::new("Boundary", plan.operations)).expect("apply").document;
    let (_, layout) = lay_out(&doc, &None, no_images());
    let mut host = RuneHost { images: &|_| None };
    let runs: Vec<_> = layout.boxes.iter().filter_map(|b| match &b.content {
        Content::Text(run) => Some((run, b.rect)), _ => None,
    }).collect();
    assert_eq!(runs.len(), cases.len());
    for ((run, rect), (family, width, text, lines)) in runs.iter().zip(cases) {
        let label = format!("{family}: {width} {text} {rect:?}");
        assert_eq!(rect[3], (lines * 20) as f32, "{label}");
        let (natural, height) = host.measure_text(run, None);
        assert_eq!(host.measure_text(run, Some(natural)).1, height, "{label}");
        assert_eq!(text_host::with_review_text(run, rect[2], |_, n| n), lines, "{label}");
        let hits = text_host::review_text_hits(run, [rect[2], rect[3]], [0., 5.], [rect[2], rect[3] - 5.]).expect("hits");
        assert_eq!(hits, [0, run.text.len()], "{label}");
        let boxes = text_host::review_text_boxes(run, [rect[2], rect[3]], 0, run.text.len());
        assert!(!boxes.is_empty() && boxes.iter().all(|b| b[0] + b[2] <= rect[2] + 0.0001), "{label}: {boxes:?}");
        assert_eq!(boxes.iter().any(|b| b[1] >= 19.), lines == 2, "{label}: {boxes:?}");
    }
    for scale in [1., 2.] {
        let Some(shot) = capture_or_skip(doc.clone(), &opts(Some(&plan.roots[0]), scale)) else { return };
        let image = decode(&shot);
        for (i, (_, width, text, lines)) in cases.iter().enumerate() {
            for line in 0..2 {
                let top = (i * 48 + line * 20) as u32 * scale as u32;
                let ink = (top..top + 20 * scale as u32).any(|y| (0..image.width()).any(|x| image.get_pixel(x, y).0[0] < 150));
                assert_eq!(ink, line < *lines, "paint {scale}x {width} {text} line {line}");
            }
        }
    }
}

#[test]
fn design_inter_stays_variable_with_rune_defaults_and_for_inline_spans() {
    use rune::text::{FontConfig, TextSystem};
    use sheet_layout::{Content, Host};
    fonts::register();
    for defaults in [true, false] {
        let mut system = TextSystem::with_config(FontConfig::new().fonts(&[fonts::INTER]).bundled_fonts(defaults).system_fonts(false));
        system.begin_frame();
        let _ = system.layout_rich("Warm", &[], rune::TextStyle::new(14., 600.).family(rune::Family::Named("Inter")), 1., None);
        let mut previous = 0.;
        for weight in [400., 500., 600., 700., 800., 900.] {
            let style = rune::TextStyle::new(84., weight).family(text_host::family("'iNtEr', sans-serif")).lh(96.).tracking(-5.46);
            let sample = "Night Shift";
            let layout = system.layout_rich(sample, &[], style, 1., None);
            let run = layout.lines().next().expect("line").runs().next().expect("glyph run");
            assert!(run.font().blob.as_ref() == fonts::INTER, "wrong font at {weight}");
            assert_eq!(run.normalized_coords().iter().any(|&c| c != 0), weight != 400.);
            assert!(layout.full_width() > previous, "{weight} had the same advance");
            previous = layout.full_width();
            let width = rune::text::text_width(previous);
            for scale in [1., 2.] {
                let constraint = text_host::paint_width(width, scale) * scale + 1. / 256.;
                assert_eq!(system.layout_rich(sample, &[], style, scale, Some(constraint)).len(), 1, "weight {weight} at {scale}x");
            }
        }
    }
    let doc = Document::empty("d", "Mixed", 0.);
    let plan = doc.import_html("<div style='font-family:Geist;font-size:24px'>A<span style='font-family:Inter;font-weight:750'>B</span><span style='font-family:Inter;font-weight:900'>C</span></div>", sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Mixed", plan.operations)).expect("apply").document;
    let (_, layout) = lay_out(&doc, &None, no_images());
    let run = layout.boxes.iter().find_map(|b| match &b.content { Content::Text(run) => Some(run), _ => None }).expect("run");
    let mut host = RuneHost { images: &|_| None };
    let (width, h) = host.measure_text(run, None);
    assert_eq!(host.measure_text(run, Some(width)).1, h);
    text_host::with_review_text(run, width, |layout, _| {
        let line = layout.lines().next().expect("line");
        let weights: Vec<_> = line.runs().filter(|r| r.font().blob.as_ref() == fonts::INTER)
            .map(|r| r.normalized_coords().to_vec()).collect();
        assert_eq!(weights.len(), 2);
        assert_ne!(weights[0], weights[1]);
    });
}

#[test]
fn selected_static_faces_report_real_weights_including_substitutions() {
    let doc = Document::empty("d", "Faces", 0.);
    let cases = [("IBM Plex Mono", 400, 400), ("IBM Plex Mono", 500, 500), ("IBM Plex Mono", 700, 700),
        ("Space Mono", 500, 400), ("Inter", 800, 800)];
    let html = cases.iter().map(|(family, request, _)| format!("<div style='font-family:{family};font-weight:{request}'>RADIO HALL</div>")).collect::<String>();
    let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Faces", plan.operations)).expect("apply").document;
    let inspected = StyledTree::inspect(&doc, &None, Env { viewport: (640., 360.) }, &plan.roots.iter().cloned().collect(), &Default::default(), Default::default());
    for (id, (family, request, rendered)) in plan.roots.iter().zip(cases) {
        let fonts = fonts::for_element(&doc, id, &inspected[id]);
        assert_eq!(fonts, [fonts::ResolvedFont { family: family.into(), weight: rendered as f32, substituted: request != rendered }]);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn system_ui_uses_the_macos_ui_face_even_after_a_missing_family() {
    let native = fonts::sample("System Font", 400, false, "Window");
    assert!(!native.is_empty());
    assert!(!native[0].substituted, "{native:?}");
    let sans = fonts::sample("sans-serif", 400, false, "Window");
    assert!(!sans.is_empty());
    assert_ne!(native[0].family, sans[0].family, "native={native:?} sans={sans:?}");
    for name in ["system-ui", "-apple-system", "BlinkMacSystemFont", "ui-sans-serif", "Missing Face, system-ui"] {
        let fonts = fonts::sample(name, 400, false, "Window");
        assert_eq!(fonts[0].family, native[0].family, "{name}");
    }
    assert_eq!(crate::text_host::family("sans-serif"), rune::Family::Sans);
}

#[test]
fn system_family_aliases_resolve_like_system_ui_without_a_substitution() {
    let system = fonts::sample("system-ui", 400, false, "Hello");
    assert!(!system.is_empty());
    for alias in ["-apple-system", "BlinkMacSystemFont", "System-UI"] {
        assert_eq!(fonts::sample(alias, 400, false, "Hello"), system, "{alias}");
    }
    assert!(fonts::sample("Not A Bundled Face", 400, false, "Hello").iter().all(|f| f.substituted));
}

#[test]
fn flex_duration_and_default_button_label_match_browser_line_boxes() {
    fonts::register();
    let doc = Document::empty("d", "D", 0.0);
    let html = r#"<div style="display:flex;width:314px;align-items:center;justify-content:space-between;gap:8px;font-family:Geist;font-size:21px;font-weight:550">
        <div>10:10</div><div style="font-family:Geist Mono,monospace;font-size:12px;letter-spacing:.4px;font-weight:400">2H 48M</div><div>12:58</div>
    </div><button style="height:48px;width:200px;padding:0 26px;font-size:16px;border:none">Book a place</button>
    <button style="display:flex;align-items:start;text-align:left;height:48px;padding:0">Custom</button>"#;
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&sheet_model::Transaction::new("Fixture", import.operations)).expect("apply").document;
    let (_, layout) = lay_out_in(&doc, &None, (402.0, 874.0), no_images());
    let label = |s: &str| layout.boxes.iter().find_map(|b| match &b.content {
        sheet_layout::Content::Text(run) if run.text == s => Some((run, b.rect)),
        _ => None,
    }).expect("label");
    let (duration, rect) = label("2H 48M");
    let lines = text_host::with_review_text(duration, rect[2], |_, visible| visible);
    assert_eq!(lines, 1, "duration {rect:?}");
    assert!(rect[3] < 20.0, "duration takes one line {rect:?}");
    let (button, rect) = label("Book a place");
    assert_eq!(button.align, sheet_css::style::TextAlign::Center);
    let bounds = layout.boxes[layout.by_node[&doc.roots[1]]].rect;
    assert!((rect[1] + rect[3] / 2.0 - bounds[1] - 24.0).abs() <= 1.0, "{rect:?} in {bounds:?}");
    let (custom, rect) = label("Custom");
    assert_eq!(custom.align, sheet_css::style::TextAlign::Left);
    assert!((rect[1] - layout.boxes[layout.by_node[&doc.roots[2]]].rect[1]).abs() <= 1.0);
}

#[test]
fn open_page_exports_crop_to_the_artwork_but_bounded_pages_keep_their_edges() {
    let mut sample = doc();
    let bounded = opts(Some("p"), 1.);
    let fixed = crate::vector::svg(Arc::new(sample.clone()), &bounded).expect("bounded page");
    assert_eq!((fixed.width, fixed.height), (300., 200.));
    let Some(sheet_model::Node::Element(page)) = sample.nodes.get_mut("p") else { panic!("page") };
    page.styles.insert("position".into(), "relative".into());
    page.styles.insert("overflow".into(), "visible".into());
    let Some(sheet_model::Node::Element(frame)) = sample.nodes.get_mut("f") else { panic!("frame") };
    frame.parent_id = Some("p".into());
    frame.styles.insert("left".into(), "800px".into());
    sample.roots.retain(|id| id != "f");

    for root in ["p", "f"] {
        let options = opts(Some(root), 1.);
        let svg = crate::vector::svg(Arc::new(sample.clone()), &options).expect("SVG");
        assert_eq!((svg.width, svg.height), (200., 120.));
        let Some(shot) = capture_or_skip(sample.clone(), &options) else { return };
        assert_eq!((shot.width, shot.height), (200, 120));
        let image = decode(&shot);
        assert!(near(image.get_pixel(0, 0), [0, 0, 255]));
        assert!(near(image.get_pixel(199, 119), [255, 0, 0]));
    }
}

#[test]
fn native_form_controls_share_geometry_and_tint_with_vector_exports() {
    let doc = Document::empty("d", "Controls", 0.);
    let html = "<main style='display:flex;align-items:center;gap:12px;accent-color:#2468db'>\
        <input type='checkbox' role='switch' checked><input type='range' value='75' style='width:180px'>\
        <input type='radio' checked><input type='checkbox' checked value='private-value'>\
        <input type='checkbox' style='appearance:none;width:32px;height:24px'></main>";
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&sheet_model::Transaction::new("Controls", import.operations)).unwrap().document;
    let (styled, layout) = lay_out(&doc, &None, no_images());
    let index = doc.index();
    let controls = index.children(&doc.roots[0]);
    let part = |i: usize, expected: [f32; 2]| {
        let b = &layout.boxes[layout.by_node[&controls[i]]];
        let [_, _, w, h] = b.rect;
        assert_eq!([w, h], expected);
        crate::form::control(&styled.nodes[b.styled], w, h)
    };
    let switch = part(0, [51., 31.]).expect("switch");
    assert_eq!(switch.parts[0].fill.to_hex(), "#2468db");
    assert_eq!(switch.parts[1].rect, [22., 2., 27., 27.]);
    let slider = part(1, [180., 32.]).expect("slider");
    assert!(slider.parts[2].rect[0] > 110.);
    assert_eq!(part(2, [20., 20.]).expect("radio").parts.len(), 2);
    assert!(part(3, [20., 20.]).expect("check").check.is_some());
    assert!(part(4, [32., 24.]).is_none());
    let svg = crate::vector::svg(Arc::new(doc), &opts(None, 1.)).unwrap().svg;
    assert!(svg.contains("#2468db") && !svg.contains("private-value"));
    assert!(svg.contains("feGaussianBlur"), "thumbs keep their shadow");
    let doc = Document::empty("d", "Disabled", 0.);
    let import = doc.import_html("<input type='radio' checked disabled>", sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&sheet_model::Transaction::new("Disabled", import.operations)).unwrap().document;
    let svg = crate::vector::svg(Arc::new(doc), &opts(None, 1.)).unwrap().svg;
    assert_eq!(svg.matches("0.46").count(), 1, "the control fades as one: {svg}");
}

#[test]
fn svg_export_draws_boxes_borders_gradients_and_wrapped_text_as_vectors() {
    let doc = Document::empty("d", "D", 0.0);
    let html = r#"<div style="position:absolute;left:0;top:0;width:240px;padding:12px;background:linear-gradient(90deg,#ff0000,#0000ff);border:2px solid #00ff00;border-radius:8px"><p style="margin:0;font-size:16px;color:#111111">A headline long enough to wrap onto a second line &amp; more</p></div>"#;
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&sheet_model::Transaction::new("Fixture", import.operations)).unwrap().document;
    let out = crate::vector::svg(Arc::new(doc), &opts(None, 1.0)).unwrap();
    assert!(out.svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""), "{}", out.svg);
    assert!(out.svg.contains("<linearGradient"), "the gradient is a vector gradient");
    assert!(out.svg.contains("stroke=\"#00ff00\""), "the border is a stroke");
    assert!(out.svg.matches("<text ").count() >= 2, "the paragraph wraps into lines: {}", out.svg);
    assert!(out.svg.contains("&amp; more"), "text is escaped");
    assert!(out.width > 200.0 && out.height > 0.0);
}

#[test]
fn svg_strokes_dash_from_attributes_css_and_ancestors() {
    let html = "<style>.dash{stroke-dasharray:10px,10px}</style>\
        <div style='position:absolute;left:0;top:0;width:100px;height:90px;background:#fff'>\
        <svg viewBox='0 0 100 90' width='100' height='90' stroke='#000' stroke-width='4' style='display:block'>\
        <path d='M0 5H100' stroke-dasharray='10 10'/>\
        <path class='dash' d='M0 15H100'/>\
        <g stroke-dasharray='10'><path d='M0 25H100'/><path d='M0 35H100' stroke-dasharray='none'/>\
        <line x1='0' y1='45' x2='100' y2='45' stroke-dashoffset='10'/></g>\
        <path d='M0 55H100' stroke-dasharray='10 -1'/>\
        <path d='M0 65H100' stroke-dasharray='0 0'/>\
        <path d='M0 75H100' stroke-dasharray='1e-9' stroke-dashoffset='inf'/>\
        <g transform='scale(-2 2) translate(-50 0)'><path d='M0 42.5H50' stroke-dasharray='5' stroke-dashoffset='5'/></g></svg></div>";
    let doc = Document::empty("dash", "Dash", 0.);
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Dash", import.operations)).expect("insert").document;
    let Some(shot) = capture_or_skip(doc, &opts(None, 1.0)) else { return };
    let image = decode(&shot);
    let inked = |x: u32, y: u32| near(image.get_pixel(x, y), [0, 0, 0]);
    for (y, dash, gap, case) in [
        (5, true, false, "attribute"),
        (15, true, false, "stylesheet"),
        (25, true, false, "inherited, odd list repeats"),
        (35, true, true, "none is solid"),
        (45, false, true, "offset starts in the gap"),
        (55, true, true, "a negative length is invalid, so solid"),
        (65, true, true, "all zeros is solid"),
        (75, true, true, "dashes too small to see are solid"),
        (85, true, false, "a transform scales dashes and offset"),
    ] {
        for x in [5, 45, 85] {
            assert_eq!(inked(x, y), dash, "{case} at {x}");
        }
        for x in [15, 55, 95] {
            assert_eq!(inked(x, y), gap, "{case} at {x}");
        }
    }
}

/// Dash values that depend on the parent, the shape's `pathLength` or an uneven transform, as paths and as
/// a picture. Every row is 100 wide with 10 on, 10 off, or shifted to start in the gap.
#[test]
fn svg_dashes_resolve_keywords_path_length_and_uneven_transforms() {
    let rows = [
        ("<path d='M0 5H100' stroke-dasharray='inherit'/>", true, false),
        ("<path d='M0 5H100' stroke-dasharray='UNSET'/>", true, false),
        ("<path d='M0 5H100' stroke-dasharray='initial'/>", true, true),
        ("<path d='M0 5H100' stroke-dashoffset='10PX'/>", false, true),
        ("<path d='M0 5H100' stroke-dashoffset='10pxpx'/>", true, false),
        ("<g stroke-dashoffset='10'><path d='M0 5H100' stroke-dashoffset='initial'/></g>", true, false),
        ("<g stroke-dashoffset='10'><path d='M0 5H100' stroke-dashoffset='inherit'/></g>", false, true),
        ("<g stroke-dashoffset='10'><path d='M0 5H100' stroke-dashoffset='NaN'/></g>", false, true),
        ("<path d='M0 5H100' pathLength='10' stroke-dasharray='1'/>", true, false),
        ("<path d='M0 5H100' pathLength='10' stroke-dasharray='1' stroke-dashoffset='1'/>", false, true),
        ("<path d='M0 5H100' pathLength='-1'/>", true, false),
        ("<path d='M0 5H100' pathLength='0'/>", true, true),
        ("<path d='M0 2.5H50' transform='scale(2)' pathLength='10' stroke-dasharray='1'/>", true, false),
        ("<path d='M0 5H25' transform='scale(4 1)' stroke-dasharray='2.5'/>", true, false),
        ("<path d='M0 5H25' transform='scale(4 1)' stroke-dasharray='2.5' stroke-dashoffset='-2.5'/>", false, true),
        ("<path d='M0 5H25' transform='scale(4 1)' pathLength='10' stroke-dasharray='1'/>", true, false),
        // A line that stays as wide has dashes that do too, but the length of its shape is still its own.
        ("<path d='M0 5H25' transform='scale(4 1)' pathLength='10' stroke-dasharray='4' vector-effect='non-scaling-stroke'/>", true, false),
        ("<g stroke-dasharray='1' stroke-dashoffset='1'><path d='M0 5H100' pathLength='10'/></g>", false, true),
        ("<path d='M0 5H100' pathLength='1e9' stroke-dasharray='1'/>", true, true),
        ("<line y1='5' x2='100' y2='5' pathLength='10' stroke-dasharray='1'/>", true, false),
        ("<polyline points='0 5 60 5 100 5' pathLength='10' stroke-dasharray='1'/>", true, false),
        ("<polygon points='0 5 100 5 100 905 0 905' pathLength='200' stroke-dasharray='1'/>", true, false),
        ("<rect y='5' width='100' height='500' pathLength='120' stroke-dasharray='1' stroke-dashoffset='-1'/>", false, true),
        ("<path d='M5 0V-25' transform='matrix(0 1 -4 0 0 0)' stroke-dasharray='2.5'/>", true, false),
        ("<path d='M0 5H25' transform='scale(4 1)' stroke-dasharray='1e-9'/>", true, true),
        // The dash over the start of the closed line carries on from its last edge.
        ("<path d='M0 5H25V500H0Z' transform='scale(4 1)' stroke-dasharray='2.5'/>", true, false),
    ];
    let body: String = rows.iter().enumerate().map(|(i, (row, ..))| format!("<g transform='translate(0 {})'>{row}</g>", i * 10)).collect();
    let height = rows.len() as u32 * 10;
    for (aspect, paths) in [("", true), ("preserveAspectRatio='xMinYMin slice'", false)] {
        let view = format!("viewBox='0 0 100 {height}' {aspect} fill='none' stroke='#000' stroke-width='4' stroke-dasharray='10'");
        let Some(image) = svg_pixels([100, height], &view, &body, paths) else { return };
        let inked = |x: u32, y: u32| near(image.get_pixel(x, y), [0, 0, 0]);
        let wrong: Vec<String> = rows.iter().enumerate().flat_map(|(i, (row, dash, gap))| {
            [(25, dash), (45, dash), (65, dash), (35, gap), (55, gap), (75, gap)].into_iter()
                .filter(move |(x, want)| inked(*x, i as u32 * 10 + 5) != **want).map(move |(x, _)| format!("{row} at {x}, as paths: {paths}"))
        }).collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}

/// What only a picture draws has its dashes measured by `pathLength` as well.
#[test]
fn svg_pictures_measure_dashes_by_path_length() {
    // A view that goes past its box: 200 pixels of a line that says it is 10 long, of which 100 show.
    let slice = "viewBox='0 0 100 50' preserveAspectRatio='xMinYMin slice'";
    for (body, shift) in [
        ("<path d='M0 25H100' stroke='#00f' stroke-width='4' pathLength='10' stroke-dasharray='1'/>", 0.0),
        ("<path d='M0 25H100' stroke='#00f' stroke-width='4' pathLength='10' stroke-dasharray='1' stroke-dashoffset='1'/>", 20.0),
        ("<path d='M0 25H100' stroke='#00f' stroke-width='4' pathLength='10' style='stroke-dasharray:1;stroke-dashoffset:-.5'/>", -10.0),
        ("<line y1='50%' x2='100%' y2='50%' stroke='#00f' stroke-width='4' pathLength='10' stroke-dasharray='1'/>", 0.0),
        // A shape measures the dashes of each element that uses it.
        ("<defs><path id='line' d='M0 25H100' pathLength='10'/></defs><use href='#line' stroke='#00f' stroke-width='4' stroke-dasharray='1'/>", 0.0),
        ("<defs><g id='line' stroke-dasharray='9'><path d='M0 25H100' pathLength='10' stroke-dasharray='inherit'/></g></defs><use href='#line' stroke='#00f' stroke-width='4' stroke-dasharray='1'/>", f32::NAN),
    ] {
        let Some(page) = svg_pixels([100, 100], slice, body, false) else { return };
        assert_inked(&page, BLUE, body, |x, y| {
            // The one that is 9 long goes on for 180 pixels.
            let gap = if shift.is_nan() { 10.0 } else { 10.0 - ((x + shift).rem_euclid(40.0) - 10.0).abs() };
            ((y - 50.0).abs() - 4.0).max(-gap)
        });
    }
    // Eight parts of a ring from the right on, in the direction of a clock, with any paint, place and clip.
    let ring = "fill='none' stroke-width='10' pathLength='8' stroke-dasharray='1'";
    for (view, body) in [
        ("viewBox='-50 -50 100 100'", format!("<circle r='40' stroke='#00f' {ring}/>")),
        ("viewBox='0 0 100 100'", format!("<linearGradient id='flat' gradientUnits='userSpaceOnUse' x2='100'><stop stop-color='#00f'/></linearGradient><ellipse cx='50' cy='50' rx='40' ry='40' stroke='url(#flat)' {ring}/>")),
        ("viewBox='0 0 1 1'", format!("<clipPath id='all'><rect width='1' height='1'/></clipPath><g clip-path='url(#all)'><circle cx='.5' cy='.5' r='.4' stroke='#00f' {}/></g>", ring.replace("'10'", "'.1'"))),
        ("viewBox='0 0 100 100'", format!("<mask id='all'><circle cx='50' cy='50' r='40' stroke='#fff' {ring}/></mask><rect width='100' height='100' fill='#00f' mask='url(#all)'/>")),
    ] {
        let Some(page) = svg_pixels([100, 100], view, &body, false) else { return };
        assert_inked(&page, BLUE, &body, |x, y| {
            let (x, y) = (x - 50.0, y - 50.0);
            let r = x.hypot(y);
            let turn = y.atan2(x).to_degrees().rem_euclid(90.0);
            // How far around the ring the closest end of a dash is.
            let end = (22.5 - (turn - 22.5).abs()).max(-(90.0 - turn)).to_radians() * r;
            ((r - 40.0).abs() - 5.0).max(-end)
        });
    }
}

/// Every list of up to three tokens: right when SVG's grammar takes it, else solid.
#[test]
fn dash_lists_parse_by_the_svg_grammar() {
    use crate::paint::svg_dashes;
    let good = [("10", 10.0), ("0", 0.0), (".5", 0.5), ("2.5PX", 2.5), ("1e1", 10.0)];
    let bad = ["none", "10pxpx", "10%", "px", "1-", "x"];
    let gaps = [" ", ",", " , ", "\n"];
    let mut lists: Vec<(String, Option<Vec<f32>>)> = vec![(String::new(), Some(Vec::new()))];
    for _ in 0..3 {
        let longest = lists.iter().map(|(_, v)| v.as_ref().map_or(0, Vec::len)).max().unwrap_or(0);
        for (text, values) in lists.clone().into_iter().filter(|(_, v)| v.as_ref().is_some_and(|v| v.len() == longest)) {
            for gap in if text.is_empty() { &[""][..] } else { &gaps[..] } {
                for (token, value) in good {
                    let values = values.iter().flatten().copied().chain([value]).collect();
                    lists.push((format!("{text}{gap}{token}"), Some(values)));
                }
                lists.extend(bad.iter().map(|token| (format!("{text}{gap}{token}"), None)));
            }
        }
    }
    assert!(lists.len() > 4000);
    for (text, values) in &lists {
        assert_eq!(&svg_dashes(text), values.as_ref().unwrap_or(&Vec::new()), "{text:?}");
        if !text.is_empty() {
            for stray in [format!("{text},"), format!(",{text}"), format!("{text},,1")] {
                assert!(svg_dashes(&stray).is_empty(), "{stray:?}");
            }
        }
    }
}

/// A line with dashes far outside the picture. One in an SVG has all of it drawn as paths, also what
/// would otherwise be a picture.
const AS_PATHS: &str = "<path d='M-90 -90h9' stroke='#000' stroke-dasharray='1'/>";

/// The pixels an SVG with this view and `body` draws on white, one to a point, and as paths or as a
/// picture, whichever the test is about.
fn svg_pixels([w, h]: [u32; 2], view: &str, body: &str, paths: bool) -> Option<image::RgbaImage> {
    let base = Document::empty("svg", "SVG", 0.);
    let html = format!("<div style='position:absolute;width:{w}px;height:{h}px;background:#fff;overflow:hidden'>\
        <svg width='{w}' height='{h}' {view} style='display:block'>{body}</svg></div>");
    let plan = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = base.apply(&sheet_model::Transaction::new("SVG", plan.operations)).expect("insert").document;
    let (styled, layout) = lay_out(&doc, &None, no_images());
    let at = layout.boxes.iter().find(|b| b.content == sheet_layout::Content::Svg).expect("SVG");
    assert_eq!(!crate::paint::picture::is_rich(&styled, at), paths, "another painter draws {body}");
    Some(decode(&capture_or_skip(doc, &opts(Some(&plan.roots[0]), 1.0))?))
}

const WHITE: [u8; 3] = [255; 3];
const BLUE: [u8; 3] = [0, 0, 255];

#[track_caller]
fn assert_pixels(page: &image::RgbaImage, wanted: &[(u32, u32, [u8; 3], &str)]) {
    let wrong: Vec<String> = wanted.iter().filter(|(x, y, want, _)| !near(page.get_pixel(*x, *y), *want))
        .map(|(x, y, want, what)| format!("{what}: {:?} and not {want:?} at {x}, {y}", &page.get_pixel(*x, *y).0[..3])).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Compares a page with one worked out by hand: `past(x, y)` is how many pixels the middle of a pixel
/// is past the edge of the ink, negative inside of it. The edge itself may be soft.
#[track_caller]
fn assert_inked(page: &image::RgbaImage, ink: [u8; 3], case: &str, past: impl Fn(f32, f32) -> f32) {
    let wrong: Vec<_> = page.enumerate_pixels().filter_map(|(x, y, p)| {
        let past = past(x as f32 + 0.5, y as f32 + 0.5);
        let want = if past < 0.0 { ink } else { WHITE };
        (past.abs() > 1.0 && !near(p, want)).then(|| format!("{:?} and not {want:?} at {x}, {y}, {past} past the edge", &p.0[..3]))
    }).collect();
    assert!(wrong.is_empty(), "{case}: {} pixels are wrong, the first {}", wrong.len(), wrong[0]);
}

#[test]
fn svg_paths_share_gradient_stops_and_leave_cycles_to_the_fallback() {
    let base = Document::empty("g", "Gradients", 0.);
    let html = "<svg width='30' height='10'><defs>\
        <linearGradient id='copy' href='#other'/><radialGradient id='other' href='#original'/>\
        <linearGradient id='original'><stop stop-color='#f00' stop-opacity='50%'/><stop stop-color='#00f'/></linearGradient>\
        <linearGradient id='a' href='#b'/><linearGradient id='b' href='#a'/></defs>\
        <rect width='10' height='10' fill='url(#copy)'/><rect x='10' width='10' height='10' fill='url(#other)'/>\
        <rect x='20' width='10' height='10' fill='url(#a) #0f0'/></svg>";
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = base.apply(&sheet_model::Transaction::new("SVG", plan.operations)).expect("insert").document;
    let (styled, layout) = lay_out(&doc, &None, no_images());
    let at = layout.boxes.iter().find(|b| b.content == sheet_layout::Content::Svg).expect("SVG");
    let mut fills = Vec::new();
    crate::paint::svg_paths(&styled, at.styled, &mut |path| fills.push(path.fill));
    let purple = Some(sheet_css::Rgba { r: 0.5, g: 0., b: 0.5, a: 0.75 });
    let green = Some(sheet_css::Rgba { r: 0., g: 1., b: 0., a: 1. });
    assert_eq!(fills, [purple, purple, green]);
}

#[test]
fn svg_stops_joins_and_steady_lines_follow_css() {
    let stops = "<defs><linearGradient id='own'><stop style='stop-color:#f00;stop-opacity:.5'/></linearGradient>\
        <linearGradient id='rule'><stop class='cool'/></linearGradient>\
        <linearGradient id='both'><stop stop-color='#0f0' style='stop-color:#f0f'/></linearGradient></defs>\
        <rect width='20' height='20' fill='url(#own)'/><rect x='20' width='20' height='20' fill='url(#rule)'/><rect x='40' width='20' height='20' fill='url(#both)'/>";
    let css = "<style>.cool{stop-color:var(--cool,#00f)}.bevel{stroke-linejoin:bevel}.steady{vector-effect:non-scaling-stroke}</style>";
    let Some(page) = svg_pixels([60, 20], "", &format!("{css}{stops}"), false) else { return };
    assert_pixels(&page, &[(10, 10, [255, 128, 128], "a style with an opacity"), (30, 10, BLUE, "a rule with a variable"), (50, 10, [255, 0, 255], "a style over an attribute")]);

    // A corner at 20, 20 with its line 20 wide, and a line 10 wide in a view 10 times as small.
    for (steady, bevel) in [("vector-effect='non-scaling-stroke'", "stroke-linejoin='bevel'"), ("style='vector-effect:non-scaling-stroke'", "style='stroke-linejoin:bevel'"), ("class='steady'", "class='bevel'")] {
        let body = format!("{css}<g {bevel}><path d='M2 9V2H9' fill='none' stroke='#00f' stroke-width='2'/></g><path d='M12 5H18' stroke='#00f' stroke-width='10' {steady}/>");
        let Some(page) = svg_pixels([200, 100], "viewBox='0 0 20 10'", &body, true) else { return };
        assert_pixels(&page, &[(11, 11, WHITE, bevel), (22, 22, BLUE, bevel), (150, 43, WHITE, steady), (150, 47, BLUE, steady), (150, 53, BLUE, steady), (150, 57, WHITE, steady)]);
        // As a picture, by what the same styles come to.
        let Some(page) = svg_pixels([200, 100], "viewBox='0 0 20 10'", &format!("<g transform='scale(1 .5)'>{}</g>", body.replace("M12 5H18", "M12 10H18")), false) else { return };
        assert_pixels(&page, &[(150, 43, WHITE, steady), (150, 47, BLUE, steady), (150, 53, BLUE, steady), (150, 57, WHITE, steady)]);
    }
}

#[test]
fn svg_numbers_split_at_signs_and_points() {
    let square = |place: &str, color: &str| format!("<rect width='10' height='10' fill='{color}' transform='{place}'/>");
    let body = square("translate(50-0)", "#f00") + &square("translate(20.5.5)", "#00f") + &square("matrix(1 0 0 1-5-5)", "#0a0") + &square("translate(1e1+30)", "#a0a")
        // What isn't a list of numbers does nothing.
        + &square("translate(45px 0)", "#0aa")
        + "<polygon points='-5-5-5 10 10 10 10-5' fill='#880' transform='translate(80 80)'/><polyline points='.5.5.5 20.5 20.5 20.5' fill='#00f' transform='translate(0 60)'/>\
           <path d='M50.5.5l9 0 0 9-9 0z' fill='#f0f' transform='translate(0 60)'/>";
    let Some(page) = svg_pixels([100, 100], "", &body, true) else { return };
    assert_pixels(&page, &[
        (55, 5, [255, 0, 0], "translate(50-0)"), (25, 5, BLUE, "translate(20.5.5)"), (2, 2, [0, 170, 170], "translate(45px 0)"), (15, 35, [170, 0, 170], "translate(1e1+30)"),
        (77, 77, [136, 136, 0], "a polygon"), (88, 88, [136, 136, 0], "a polygon"), (73, 77, WHITE, "a polygon"), (3, 78, BLUE, "a polyline"), (17, 64, WHITE, "a polyline"),
        (55, 65, [255, 0, 255], "a path"), (48, 65, WHITE, "a path"),
    ]);
    let Some(page) = svg_pixels([20, 20], "", &square("matrix(1 0 0 1-5-5)", "#0a0"), true) else { return };
    assert_pixels(&page, &[(2, 2, [0, 170, 0], "matrix(1 0 0 1-5-5)"), (7, 2, WHITE, "matrix(1 0 0 1-5-5)")]);
}

/// Both painters draw the same, and each transform picks the one it should.
#[test]
fn svg_transforms_are_the_same_as_paths_and_as_a_picture() {
    for (transform, picture, m) in [
        ("skewX(45)", true, [1.0, 0.0, 1.0, 1.0, 0.0, 0.0]),
        ("skewY(45)", true, [1.0, 1.0, 0.0, 1.0, 0.0, 0.0]),
        ("translate(50-0) skewX(-45)", true, [1.0, 0.0, -1.0, 1.0, 50.0, 0.0]),
        ("skewX(45)skewY(-45)", true, [0.0, -1.0, 1.0, 1.0, 0.0, 0.0]),
        ("scale(2-1)translate(0-50)", true, [2.0, 0.0, 0.0, -1.0, 0.0, 50.0]),
        ("matrix(.5 0 0-1 10 60)", true, [0.5, 0.0, 0.0, -1.0, 10.0, 60.0]),
        ("matrix(1 0 0 1-5-5)", false, [1.0, 0.0, 0.0, 1.0, -5.0, -5.0]),
        ("translate(80)scale(-1 1)", false, [-1.0, 0.0, 0.0, 1.0, 80.0, 0.0]),
        ("skewX(0)", false, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        ("skewX(20) skewX(-20)", false, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
    ] {
        let [a, b, c, d, e, f] = m;
        let det: f32 = a * d - b * c;
        let shape = format!("<rect x='10' y='15' width='30' height='20' fill='#00f' transform='{transform}'/>");
        for (body, paths) in [(shape.clone(), !picture), (AS_PATHS.to_owned() + &shape, true)] {
            let Some(page) = svg_pixels([100, 100], "", &body, paths) else { return };
            assert_inked(&page, BLUE, transform, |x, y| {
                let (x, y) = (x - e, y - f);
                let (u, v) = ((d * x - c * y) / det, (a * y - b * x) / det);
                // How far past each pair of sides, in pixels.
                (((u - 25.0).abs() - 15.0) * det.abs() / c.hypot(d)).max(((v - 25.0).abs() - 10.0) * det.abs() / a.hypot(b))
            });
        }
    }
}

/// Arcs stay on the ellipse they are from, seen through any transform.
#[test]
fn svg_arcs_keep_their_ellipse_through_any_transform() {
    let (rx, ry, tilt) = (36.0f32, 12.0f32, 30.0f32);
    let (sin, cos) = tilt.to_radians().sin_cos();
    let at = |t: f32| [50.0 + rx * t.cos() * cos - ry * t.sin() * sin, 50.0 + rx * t.cos() * sin + ry * t.sin() * cos];
    let ([x0, y0], [x1, y1]) = (at(0.4), at(2.4));
    let arcs = format!("<path d='M{x0} {y0}A{rx} {ry} {tilt} 0 1 {x1} {y1}A{rx} {ry} {tilt} 1 1 {x0} {y0}Z' fill='#00f'/>");
    for (transform, [a, b, c, d, e, f]) in [
        ("rotate(90 50 50)", [0.0, 1.0, -1.0, 0.0, 100.0, 0.0]),
        ("translate(100 0) scale(-1 1)", [-1.0, 0.0, 0.0, 1.0, 100.0, 0.0]),
        ("scale(1-1)translate(0-100)", [1.0, 0.0, 0.0, -1.0, 0.0, 100.0]),
        ("translate(-15 20) scale(1.3 .6)", [1.3, 0.0, 0.0, 0.6, -15.0, 20.0]),
        ("translate(-50) skewX(45)", [1.0, 0.0, 1.0, 1.0, -50.0, 0.0]),
        ("matrix(-.8 .3 .4 .9 65 -10)", [-0.8, 0.3, 0.4, 0.9, 65.0, -10.0]),
    ] {
        let det: f32 = a * d - b * c;
        let Some(page) = svg_pixels([100, 100], "", &format!("{AS_PATHS}<g transform='{transform}'>{arcs}</g>"), true) else { return };
        assert_inked(&page, BLUE, transform, |x, y| {
            let (x, y) = (x - e, y - f);
            let (u, v) = ((d * x - c * y) / det - 50.0, (a * y - b * x) / det - 50.0);
            // On the ellipse this is 1, and how fast it grows there makes pixels of it.
            let (p, q) = ((u * cos + v * sin) / rx, (v * cos - u * sin) / ry);
            let (du, dv) = (p * cos / rx - q * sin / ry, p * sin / rx + q * cos / ry);
            let r = p.hypot(q).max(1e-6);
            (r - 1.0) * r / ((d * du - b * dv) / det).hypot((a * dv - c * du) / det).max(1e-6)
        });
    }
}

/// Curves are cut into lines for the size they are drawn at, and thick ones have no gaps between those
/// and no spike where they close.
#[test]
fn svg_curves_stay_smooth_in_a_small_view() {
    let from_center = |x: f32, y: f32| (x - 100.0).hypot(y - 100.0);
    let Some(page) = svg_pixels([200, 200], "viewBox='0 0 2 2'", "<circle cx='1' cy='1' r='.9' fill='#00f'/>", true) else { return };
    assert_inked(&page, BLUE, "a disc", |x, y| from_center(x, y) - 90.0);
    // As a picture too, which a view that goes past its box always is.
    let flat = "<linearGradient id='flat'><stop stop-color='#00f'/></linearGradient>";
    for (view, body) in [
        ("viewBox='0 0 2 2'", format!("{flat}<circle cx='1' cy='1' r='.9' fill='url(#flat)'/>")),
        ("viewBox='0 0 2 2'", format!("{flat}<ellipse cx='1' cy='1' rx='.9' ry='.9' fill='url(#flat)'/>")),
        ("viewBox='0 0 4 2' preserveAspectRatio='xMinYMin slice'", "<circle cx='1' cy='1' r='.9' fill='#00f'/>".to_owned()),
    ] {
        let Some(page) = svg_pixels([200, 200], view, &body, false) else { return };
        assert_inked(&page, BLUE, &body, |x, y| from_center(x, y) - 90.0);
    }
    for (view, r) in [(2.0f32, 0.63f32), (20.0, 6.3), (24.0, 7.1), (200.0, 63.7), (2000.0, 611.0)] {
        for cap in ["butt", "round"] {
            let k = 200.0 / view;
            let ring = format!("<circle cx='{0}' cy='{0}' r='{r}' fill='none' stroke='#00f' stroke-width='{1}' stroke-linecap='{cap}'/>", view / 2.0, 40.0 / k);
            let Some(page) = svg_pixels([200, 200], &format!("viewBox='0 0 {view} {view}'"), &ring, true) else { return };
            assert_inked(&page, BLUE, &format!("a ring in a view of {view}"), |x, y| (from_center(x, y) - r * k).abs() - 20.0);
        }
    }
}

/// A line goes through everything its shape does, and gets as thick in each direction as that makes it.
#[test]
fn svg_lines_scale_with_their_view_and_transforms() {
    let square = |attributes: &str| format!("<rect x='5' y='10' width='15' height='20' fill='none' stroke='#00f' stroke-width='2' {attributes}/>");
    let dashed = "<path d='M0 38H100' stroke='#f00' stroke-width='2' stroke-dasharray='10'/>";
    // Every one is drawn from 20 to 80 and from 10 to 30.
    for (view, body, across, down) in [
        // The dashed line next to it has this drawn as paths.
        ("viewBox='0 0 100 40'", dashed.to_owned() + &square("transform='scale(4 1)'"), 4.0, 1.0),
        ("viewBox='0 0 100 40'", format!("{dashed}<g transform='matrix(-4 0 0 1 100 0)'>{}</g>", square("")), 4.0, 1.0),
        ("viewBox='0 0 100 40'", format!("{dashed}<g transform='scale(4 1)'>{}</g>", square("vector-effect='non-scaling-stroke'")), 1.0, 1.0),
        ("viewBox='0 0 100 40'", format!("{dashed}<g transform='scale(4 1)'>{}</g>", square("style='vector-effect:non-scaling-stroke'")), 1.0, 1.0),
        ("viewBox='0 0 25 40' preserveAspectRatio='none'", square(""), 4.0, 1.0),
        ("viewBox='0 0 25 40' preserveAspectRatio='none'", square("vector-effect='non-scaling-stroke'"), 1.0, 1.0),
        ("viewBox='0 0 25 40' preserveAspectRatio='none'", square("style='vector-effect:non-scaling-stroke'"), 1.0, 1.0),
        // Without dashes to measure a scaled shape is a picture, which has to look the same.
        ("viewBox='0 0 100 40'", square("transform='scale(4 1)'"), 4.0, 1.0),
    ] {
        let paths = body.contains("dash") || view.contains("none");
        let Some(page) = svg_pixels([100, 40], view, &body, paths) else { return };
        for (x, y, p) in page.enumerate_pixels().filter(|(_, y, _)| *y < 35) {
            let [past_x, past_y] = [((x as f32 - 49.5).abs() - 30.0), ((y as f32 - 19.5).abs() - 10.0)];
            let inside = |by: f32| past_x < by * across && past_y < by * down;
            let want = if inside(1.0) && !inside(-1.0) { BLUE } else { WHITE };
            assert!(near(p, want), "{view} {body}: {p:?} and not {want:?} at {x}, {y}");
        }
        assert!(!body.contains("dash") || near(page.get_pixel(5, 37), [255, 0, 0]) && near(page.get_pixel(15, 37), WHITE), "{body}: the dashes stay");
    }
    // A view that keeps its shape scales lines alike, and sits where it says.
    for (size, place, [left, top]) in [
        ([200, 100], "", [50.0, 0.0]), ([100, 200], "", [0.0, 50.0]),
        ([200, 100], "preserveAspectRatio='xMaxYMin meet'", [100.0, 0.0]), ([100, 200], "preserveAspectRatio='xMaxYMin meet'", [0.0, 0.0]),
    ] {
        let Some(page) = svg_pixels(size, &format!("viewBox='0 0 10 10' {place}"), "<path d='M0 5H10' stroke='#00f' stroke-width='2'/>", true) else { return };
        assert_inked(&page, BLUE, &format!("{size:?} {place}"), |x, y| ((x - left - 50.0).abs() - 50.0).max((y - top - 50.0).abs() - 10.0));
    }
}

/// A line may be wider than Rune outlines one, in the units it is outlined in.
#[test]
fn svg_lines_are_drawn_however_wide_they_are() {
    let stretched = "viewBox='0 0 1 200' preserveAspectRatio='none'";
    for (size, view, body, [left, top, right, bottom]) in [
        // 4,800 units to one of the line, which is 16 wide.
        ([1200, 200], stretched, "<path d='M0 100H1' stroke='#00f' stroke-width='16'/>", [0.0, 92.0, 1200.0, 108.0]),
        ([1200, 200], stretched, "<path d='M0 100H1' stroke='#00f' stroke-width='16' stroke-dasharray='.5'/>", [0.0, 92.0, 600.0, 108.0]),
        ([1200, 200], stretched, "<path d='M.5 0V200' stroke='#00f' stroke-width='.5'/>", [300.0, 0.0, 900.0, 200.0]),
        ([1200, 200], stretched, "<path d='M.5 0V200' stroke='#00f' stroke-width='1e-9'/>", [600.0, 0.0, 600.0, 200.0]),
        // As wide in every direction, with its middle far to the left and a corner or a way back there.
        ([100, 100], "", "<path d='M-34950 0V100h-1' fill='none' stroke='#00f' stroke-width='70000'/>", [0.0, 0.0, 50.0, 100.0]),
        ([100, 100], "", "<path d='M-34950 0V100z' fill='none' stroke='#00f' stroke-width='70000'/>", [0.0, 0.0, 50.0, 100.0]),
    ] {
        let Some(page) = svg_pixels(size, view, body, true) else { return };
        assert_inked(&page, BLUE, body, |x, y| (left - x).max(x - right).max(top - y).max(y - bottom));
    }
}

/// Through any transform the line of a circle is what lies between two circles, seen through that
/// transform, in one even layer.
#[test]
fn svg_lines_keep_their_outline_through_skews() {
    for [a, b, c, d] in [[4.0f32, 0.0, 0.0, 1.0], [1.0, 0.0, 1.2, 1.0], [-2.0, 0.5, 0.3, 1.5], [0.6, 2.4, -1.4, 0.2], [12.0, 0.0, 0.0, 0.4]] {
        for (ink, opacity) in [(BLUE, 1.0), ([128, 128, 255], 0.5)] {
            let ring = format!("{AS_PATHS}<circle r='7' fill='none' stroke='#00f' stroke-opacity='{opacity}' stroke-width='4' transform='matrix({a} {b} {c} {d} 100 100)'/>");
            let Some(page) = svg_pixels([200, 200], "", &ring, true) else { return };
            let det = a * d - b * c;
            assert_inked(&page, ink, &format!("{a} {b} {c} {d}"), |x, y| {
                let (x, y) = (x - 100.0, y - 100.0);
                let (u, v) = ((d * x - c * y) / det, (a * y - b * x) / det);
                let r = u.hypot(v);
                // From units to pixels by how fast the distance grows there.
                let slope = ((d * u - b * v) / det).hypot((a * v - c * u) / det) / r.max(1e-6);
                ((r - 7.0).abs() - 2.0) / slope
            });
        }
    }
}

#[test]
fn svg_lines_join_as_they_say() {
    let css = "<style>.cut{stroke-miterlimit:1}.sharp{stroke-miterlimit:var(--limit,2)}</style>";
    // The tip of the corner, and halfway from there to where a cut goes.
    for (around, own, tip, half) in [
        ("", "", true, true), ("", "stroke-linejoin='round'", false, true), ("", "stroke-linejoin='bevel'", false, false), ("stroke-linejoin='round'", "", false, true),
        ("style='stroke-linejoin:bevel'", "", false, false), ("stroke-linejoin='bevel'", "stroke-linejoin='miter'", true, true), ("stroke-linejoin='bevel'", "stroke-linejoin='inherit'", false, false),
        ("stroke-linejoin='bevel'", "stroke-linecap='round'", false, false), ("stroke-miterlimit='1'", "", false, false), ("stroke-miterlimit='1'", "stroke-miterlimit='2'", true, true),
        ("style='stroke-miterlimit:1'", "", false, false), ("", "style='stroke-miterlimit:1'", false, false), ("class='cut'", "", false, false), ("", "class='cut'", false, false),
        ("class='cut'", "class='sharp'", true, true), ("", "stroke-miterlimit='2' class='cut'", false, false), ("class='cut'", "style='stroke-miterlimit:initial'", true, true),
        ("class='cut'", "style='stroke-miterlimit:inherit'", false, false),
    ] {
        for (view, paths) in [("viewBox='0 0 10 10'", true), ("viewBox='0 0 10 10' preserveAspectRatio='xMidYMid slice'", false)] {
            let body = format!("{css}<g {around}><path d='M2 9V2H9' fill='none' stroke='#00f' stroke-width='2' {own}/></g>");
            let Some(page) = svg_pixels([100, 100], view, &body, paths) else { return };
            let case = format!("{around} {own}, as paths: {paths}");
            let ink = |drawn: bool| if drawn { BLUE } else { WHITE };
            assert_pixels(&page, &[(11, 11, ink(tip), &case), (14, 14, ink(half), &case), (17, 17, BLUE, &case), (31, 31, WHITE, &case)]);
        }
    }
    // Through a scale of its own a corner is joined as it is before that.
    for (join, tip) in [("miter", BLUE), ("bevel", WHITE)] {
        let body = format!("{AS_PATHS}<path d='M2 9V2H9' fill='none' stroke='#00f' stroke-width='2' stroke-linejoin='{join}' transform='scale(20 10)'/>");
        let Some(page) = svg_pixels([200, 100], "", &body, true) else { return };
        assert_pixels(&page, &[(22, 11, tip, join), (36, 18, BLUE, join)]);
    }
}

/// A line with many corners is joined at each of them, whatever pieces it is drawn in, and ends as it says.
#[test]
fn svg_lines_with_many_corners_are_joined_at_all_of_them() {
    // 12 to the right, 20 down, 12 to the right, 20 up, and so on.
    let points: Vec<[f32; 2]> = (0..600usize).map(|i| [10.0 + 12.0 * i.div_ceil(2) as f32, if i / 2 % 2 == 0 { 20.0 } else { 40.0 }]).collect();
    let line: String = points.iter().map(|[x, y]| format!("{x},{y} ")).collect();
    for (join, cap) in [("miter", "butt"), ("miter", "round"), ("bevel", "round"), ("round", "round"), ("round", "butt")] {
        for squeeze in [1.0f32, 0.75] {
            let body = format!("{AS_PATHS}<polyline points='{line}' fill='none' stroke='#00f' stroke-width='6' stroke-linejoin='{join}' stroke-linecap='{cap}' transform='scale(1 {squeeze})'/>");
            let Some(page) = svg_pixels([3630, 60], "", &body, true) else { return };
            assert_inked(&page, BLUE, &format!("{join} {cap} {squeeze}"), |x, y| {
                let edge = |[ax, ay]: [f32; 2], [bx, by]: [f32; 2]| {
                    let (dx, dy) = ((ax.min(bx) - x).max(x - ax.max(bx)), (ay.min(by) - y / squeeze).max(y / squeeze - ay.max(by)));
                    if ay == by { dx.max(dy - 3.0) } else { dy.max(dx - 3.0) }
                };
                let corner = |i: usize, [px, py]: [f32; 2]| {
                    let (dx, dy) = ((x - px).abs(), (y / squeeze - py).abs());
                    match if i == 0 || i == points.len() - 1 { cap } else { join } {
                        "miter" => dx.max(dy) - 3.0,
                        "bevel" => (dx + dy - 3.0) / 2.0f32.sqrt(),
                        "round" => dx.hypot(dy) - 3.0,
                        _ => f32::MAX,
                    }
                };
                // Only what is around the pixel can be the closest.
                let from = (((x - 10.0) / 6.0) as usize).saturating_sub(6).min(points.len() - 14);
                let edges = points[from..from + 14].windows(2).map(|ends| edge(ends[0], ends[1]));
                edges.chain((from..from + 14).map(|i| corner(i, points[i]))).fold(f32::MAX, f32::min) * squeeze
            });
        }
    }
    // One thinner than a pixel is as faint all along, also where its pieces meet.
    let level: String = (0..600).map(|i| format!("{},10.5 ", i * 5)).collect();
    let Some(page) = svg_pixels([3000, 20], "", &format!("<polyline points='{level}' fill='none' stroke='#000' stroke-width='.5'/>"), true) else { return };
    let tones: Vec<u8> = (2..2990).map(|x| page.get_pixel(x, 10).0[0]).collect();
    let (dark, light) = (tones.iter().min().copied().unwrap_or(0), tones.iter().max().copied().unwrap_or(255));
    assert!((90..=165).contains(&dark) && (90..=165).contains(&light), "from {dark} to {light}");
}

/// Thousands of samples in a line that crosses itself all the time are drawn right away.
#[test]
fn svg_lines_with_thousands_of_corners_are_drawn_right_away() {
    let points: String = (0..40_000).map(|i| format!("{},{} ", i as f32 / 100.0, 20 + i * 7919 % 61)).collect();
    for (view, more) in [("viewBox='0 0 400 100'", ""), ("viewBox='0 0 400 50' preserveAspectRatio='none'", ""), ("viewBox='0 0 400 50' preserveAspectRatio='none'", "vector-effect='non-scaling-stroke'")] {
        let start = std::time::Instant::now();
        let Some(page) = svg_pixels([400, 100], view, &format!("<polyline points='{points}' fill='none' stroke='#00f' {more}/>"), true) else { return };
        let took = start.elapsed();
        assert!(near(page.get_pixel(200, 50), BLUE), "{view} {more}");
        assert!(took < std::time::Duration::from_secs(5), "{view} {more} took {took:?}");
    }
}

/// A chart may be millions of units long and drawn a millionth as wide.
#[test]
fn svg_lines_of_a_long_axis_are_drawn() {
    let view = "viewBox='0 0 86400000 100' preserveAspectRatio='none'";
    for (line, dashed) in [("M0 50H86400000", false), ("M0 50H43200000 86400000", false), ("M0 50H86400000' stroke-dasharray='8640000", true), ("M0 50L86400000 50' vector-effect='non-scaling-stroke", false)] {
        let Some(page) = svg_pixels([200, 100], view, &format!("<path d='{line}' fill='none' stroke='#00f' stroke-width='10'/>"), true) else { return };
        assert_inked(&page, BLUE, line, |x, y| {
            let gap = if dashed { 10.0 - (x.rem_euclid(40.0) - 10.0).abs() } else { 10.0 };
            ((y - 50.0).abs() - 5.0).max(-gap)
        });
    }
    // Up and down by the hour. Every line is as thick from top to bottom as one that is level.
    let points: String = (0..=24).map(|hour| format!("{},{} ", hour * 3_600_000, if hour % 2 == 0 { 30 } else { 70 })).collect();
    let Some(page) = svg_pixels([240, 100], view, &format!("<polyline points='{points}' fill='none' stroke='#00f' stroke-width='10'/>"), true) else { return };
    for x in 0..240 {
        let along = (x as f32 + 0.5) / 10.0;
        let middle = 30.0 + 40.0 * (1.0 - (along.rem_euclid(2.0) - 1.0).abs());
        for y in 0..100 {
            let past = (y as f32 + 0.5 - middle).abs() - 5.0;
            let p = page.get_pixel(x, y);
            // A line that climbs four pixels in one is soft over that many.
            assert!(past.abs() < 3.0 || near(p, if past < 0.0 { BLUE } else { WHITE }), "{p:?} at {x}, {y}, {past} past the line");
        }
    }
    // One that goes far past the picture, with corners outside of it, at its own size.
    for more in ["", "stroke-dasharray='300000'"] {
        let line = format!("<path d='M-150000 50V60M-150000 50H150000V60H-150000' fill='none' stroke='#00f' stroke-width='4' {more}/>");
        let Some(page) = svg_pixels([100, 100], "", &line, true) else { return };
        assert_pixels(&page, &[(50, 50, BLUE, more), (50, 55, WHITE, more)]);
    }
}

#[test]
fn svg_picture_dashes_resolve_percent_offset_and_non_scaling_budget() {
    // Percentage stroke-dashoffset and stroke-dasharray under pathLength normalization in picture mode.
    let Some(page) = svg_pixels(
        [100, 100],
        "viewBox='0 0 100 100' preserveAspectRatio='xMinYMin slice'",
        "<path d='M0 50H100' fill='none' stroke='#00f' stroke-width='10' pathLength='50' stroke-dasharray='10' stroke-dashoffset='10%'/>",
        false,
    ) else { return };
    assert_pixels(&page, &[
        (10, 50, WHITE, "first 20px shifted into gap by 10% offset"),
        (30, 50, BLUE, "dash from 20..40"),
        (50, 50, WHITE, "gap from 40..60"),
        (70, 50, BLUE, "dash from 60..80"),
        (90, 50, WHITE, "gap from 80..100"),
    ]);

    let Some(pct_dash) = svg_pixels(
        [100, 100],
        "viewBox='0 0 100 100' preserveAspectRatio='xMinYMin slice'",
        "<path d='M0 50H100' fill='none' stroke='#00f' stroke-width='10' pathLength='50' stroke-dasharray='10%'/>",
        false,
    ) else { return };
    assert_pixels(&pct_dash, &[
        (10, 50, BLUE, "10% dash scaled by 2x pathLength -> 0..20"),
        (30, 50, WHITE, "gap from 20..40"),
    ]);

    // Non-scaling-stroke dash budget must use transformed length, not source length.
    let Some(scaled) = svg_pixels(
        [100, 100],
        "viewBox='0 0 1000000 1000000' preserveAspectRatio='xMinYMin slice'",
        "<path d='M0 500000H1000000' fill='none' stroke='#00f' stroke-width='10' vector-effect='non-scaling-stroke' stroke-dasharray='5 3'/>",
        false,
    ) else { return };
    assert_pixels(&scaled, &[
        (2, 50, BLUE, "first 5px dash"),
        (6, 50, WHITE, "3px gap must not turn solid"),
        (10, 50, BLUE, "second 5px dash"),
        (14, 50, WHITE, "second 3px gap must not turn solid"),
    ]);

    // Nested <svg> viewBox must also feed into non-scaling-stroke dash budgets.
    let Some(nested) = svg_pixels(
        [100, 100],
        "viewBox='0 0 100 100'",
        "<svg width='100' height='100' viewBox='0 0 1000000 1000000'><rect width='1000000' height='1000000' fill='#fff'/><path d='M0 500000H1000000' fill='none' fill-rule='evenodd' stroke='#00f' stroke-width='10' vector-effect='non-scaling-stroke' stroke-dasharray='5 3'/></svg>",
        false,
    ) else { return };
    assert_pixels(&nested, &[
        (2, 50, BLUE, "nested svg first dash"),
        (6, 50, WHITE, "nested svg gap must not turn solid"),
        (10, 50, BLUE, "nested svg second dash"),
        (14, 50, WHITE, "nested svg second gap must not turn solid"),
    ]);

    // Distant-origin small closed square under nonuniform transform must keep all four corners.
    let Some(distant) = svg_pixels(
        [40, 40],
        "viewBox='0 0 40 40'",
        "<path d='M0 38H4' stroke='#f00' stroke-width='1' stroke-dasharray='2'/><path d='M1000010 1000010h4v4h-4z' transform='matrix(2 0 0 1 -2000000 -1000000)' fill='none' stroke='#00f' stroke-width='2'/>",
        true,
    ) else { return };
    assert_pixels(&distant, &[
        (24, 10, BLUE, "top edge of 20..28 x 10..14 square"),
        (24, 14, BLUE, "bottom edge of 20..28 x 10..14 square"),
        (20, 12, BLUE, "left edge"),
        (28, 12, BLUE, "right edge"),
    ]);
}

#[test]
fn svg_path_length_handles_tiny_curves_and_degenerate_segments() {
    // Tiny quadratic curve length must preserve relative accuracy (exact arc length of M0 0Q0 1e-8 1e-8 1e-8 is ~1.623e-8, not chord 1.414e-8).
    let tiny = crate::paint::path_length("M0 0Q0 1e-8 1e-8 1e-8");
    let expected = 1.6232e-8f32;
    assert!((tiny - expected).abs() / expected < 0.01, "tiny curve length {tiny:e} should be near {expected:e}");

    // Small closed cubic loop whose endpoints coincide must still measure its loop length (~0.01836), not 0.
    let closed_loop = crate::paint::path_length("M0 0C0 .01 .01 .01 0 0");
    let expected_loop = 0.01835552f32;
    assert!((closed_loop - expected_loop).abs() / expected_loop < 0.01, "closed cubic loop length {closed_loop} should be near {expected_loop}");

    // Superseded distant moveto must not inflate normalization bounds and collapse a drawn segment.
    let superseded = crate::paint::path_length("M-1e10 -1e10M0 0H100");
    assert!((superseded - 100.0).abs() < 0.01, "superseded moveto length {superseded} should be 100");

    // Zero-radius arc represents a straight line and must not inflate bounds by the unused radius.
    let zero_arc = crate::paint::path_length("M0 0A0 1e10 0 0 1 100 0");
    assert!((zero_arc - 100.0).abs() < 0.01, "zero-radius arc length {zero_arc} should be 100");

    // Closing an empty subpath must preserve the starting point for subsequent commands.
    let closed_empty = crate::paint::path_length("M0 0ZH100");
    assert!((closed_empty - 100.0).abs() < 0.01, "M0 0ZH100 length {closed_empty} should be 100");
    let superseded_closed = crate::paint::path_length("M-1e10 -1e10ZM0 0H100");
    assert!((superseded_closed - 100.0).abs() < 0.01, "superseded closed moveto length {superseded_closed} should be 100");
}

#[test]
fn css_matrix_reaches_raster_and_vector_exports() {
    let mut d = doc();
    let Some(sheet_model::Node::Element(node)) = d.nodes.get_mut("b") else { panic!("missing child") };
    node.styles.insert("transform".into(), "matrix(1, 0, .5, 1, 40, 10)".into());
    node.styles.insert("transform-origin".into(), "0 0".into());

    let options = opts(Some("f"), 1.0);
    let svg = crate::vector::svg(Arc::new(d.clone()), &options).expect("SVG export");
    assert!(svg.svg.contains("matrix(1 0 0.5 1 40 10)"));
    let Some(capture) = capture_or_skip(d.clone(), &options) else { return };
    let image = decode(&capture);
    if capture.approximate {
        assert!(near(image.get_pixel(10, 10), [0, 0, 255]), "the untransformed child is visible");
        assert!(near(image.get_pixel(65, 30), [255, 0, 0]), "the software painter omits the skew");
    } else {
        assert!(near(image.get_pixel(10, 10), [255, 0, 0]), "the untransformed child is gone");
        assert!(near(image.get_pixel(65, 30), [0, 0, 255]), "the transformed child paints at its new location");
    }

    let selection = opts(Some("b"), 1.0);
    let svg = crate::vector::svg(Arc::new(d.clone()), &selection).expect("SVG selection");
    assert_eq!((svg.width, svg.height), (60.0, 40.0));
    let Some(capture) = capture_or_skip(d, &selection) else { return };
    assert_eq!((capture.width, capture.height), (60, 40));
    // Without the skew, the transformed crop shows the red parent at its center.
    let center = if capture.approximate { [255, 0, 0] } else { [0, 0, 255] };
    assert!(near(decode(&capture).get_pixel(30, 20), center));
}

#[test]
fn percent_decoding_keeps_multibyte_text_whole() {
    // A `%` right before a multibyte character once sliced the str mid-character and panicked.
    assert_eq!(crate::images::percent_decode("a%é%41"), "a%éA".as_bytes());
    assert_eq!(crate::images::percent_decode("%"), "%".as_bytes());
    assert_eq!(crate::images::percent_decode("%E2%9C%93"), "✓".as_bytes());
}

#[test]
fn paint_only_edits_restyle_without_moving_boxes() {
    fonts::register();
    let doc = Document::empty("d", "D", 0.0);
    let html = r#"<div style="position:absolute;left:0;top:0;width:300px;--brand:#ff0000"><p style="margin:0;color:var(--brand)">Hello there</p><div style="width:40px;height:40px;background:#000"></div></div>
        <div style="position:absolute;left:400px;top:0;width:300px"><p style="margin:0;color:#00ff00">Second frame</p></div>"#;
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&sheet_model::Transaction::new("Fixture", import.operations)).unwrap().document;
    let (styled, layout) = lay_out(&doc, &None, no_images());
    let element = |d: &Document, parent: &str, nth: usize| d.index().children(parent)[nth].clone();
    let (a, b) = (doc.roots[0].clone(), doc.roots[1].clone());
    let (swatch, second) = (element(&doc, &a, 1), element(&doc, &b, 0));

    // A token, a fill, a shadow and a transform in two frames: boxes stay, paint follows.
    let mut next = doc.clone();
    fn set(next: &mut Document, id: &str, k: &str, v: &str) {
        let Some(sheet_model::Node::Element(e)) = next.nodes.get_mut(id) else { panic!("element {id}") };
        e.styles.insert(k.into(), v.into());
    }
    let set_all = |next: &mut Document| {
    set(next, &a, "--brand", "#0000ff");
    set(next, &swatch, "background", "#123456");
    set(next, &swatch, "box-shadow", "0 0 30px #000");
    set(next, &swatch, "transform", "rotate(45deg)");
    set(next, &second, "color", "#ff00ff");
    };
    set_all(&mut next);
    let (fast_styled, fast) = restyle_paint_only(&next, &None, &styled, &layout).expect("paint-only edit restyles in place");
    let (full_styled, full) = lay_out(&next, &None, no_images());
    assert_eq!(fast.boxes.len(), full.boxes.len());
    for (x, y) in fast.boxes.iter().zip(&full.boxes) {
        assert_eq!((x.rect, x.hit_bounds, x.paint_bounds, x.styled), (y.rect, y.hit_bounds, y.paint_bounds, y.styled));
        assert_eq!(x.content, y.content);
    }
    for (x, y) in fast_styled.nodes.iter().zip(&full_styled.nodes) {
        assert_eq!(x.style, y.style);
    }

    // A size change moves boxes: lay the page out.
    set(&mut next, &swatch, "width", "80px");
    assert!(restyle_paint_only(&next, &None, &styled, &layout).is_none());

    // A page-size shrink changes the containing block: lay the page out.
    let mut shrunk = doc.clone();
    let base_page = page_box(&doc, &None);
    shrunk.metadata.page = Some(sheet_model::PageSize { width: base_page.0 as f64, height: (base_page.1 - 200.0).max(100.0) as f64 });
    assert!(restyle_paint_only(&shrunk, &None, &styled, &layout).is_none());

    // An anonymous wrapper around text + inline-block gets recoloured, and inline decoration
    // changes fall back to full layout.
    let mixed = Document::empty("m", "M", 0.0);
    let imp = mixed
        .import_html(
            r#"<div style="position:absolute;left:0;top:0;width:300px"><p style="margin:0;color:#111111">Hello <span style="display:inline-block">World</span> <em style="padding:2px;background:#eeeeee">Tag</em></p></div>"#,
            sheet_model::html::Target::Append { parent: None },
        )
        .unwrap();
    let mixed = mixed.apply(&sheet_model::Transaction::new("M", imp.operations)).unwrap().document;
    let (m_styled, m_layout) = lay_out(&mixed, &None, no_images());
    let p_id = mixed.index().children(&mixed.roots[0])[0].clone();
    let em_id = mixed.index().children(&p_id).iter().find(|id| mixed.element(id).is_some_and(|e| e.tag == "em")).unwrap().clone();
    let mut recolored_p = mixed.clone();
    set(&mut recolored_p, &p_id, "color", "#0000ff");
    let (_, full_p) = lay_out(&recolored_p, &None, no_images());
    if let Some((_, fast_p)) = restyle_paint_only(&recolored_p, &None, &m_styled, &m_layout) {
        for (x, y) in fast_p.boxes.iter().zip(&full_p.boxes) {
            assert_eq!(x.content, y.content);
        }
    }
    let mut recolored_em = mixed.clone();
    set(&mut recolored_em, &em_id, "background", "#ff0000");
    assert!(restyle_paint_only(&recolored_em, &None, &m_styled, &m_layout).is_none());
}

#[test]
fn zoomed_out_rows_keep_controls_and_a_hint_of_their_text() {
    let html = r#"<main style="width:900px;height:600px;background:#101010">
        <section style="width:600px;height:400px;background:#181818">
            <div style="display:flex;align-items:center;height:56px">
                <span style="width:200px;font-size:16px;color:white">Notifications</span>
                <div style="width:44px;height:24px;background:#00ff00"></div>
            </div>
        </section>
    </main>"#;
    let doc = Document::empty("rows", "Rows", 0.);
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Rows", plan.operations)).expect("insert").document;
    let (styled, layout) = lay_out(&doc, &None, no_images());
    let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, media: &NoMedia, images: no_images(), skip: None, scale: 1.0 };
    let frame = paint.boxed_lod(paint.roots()[0], [0., 0.], 0.12, &|_| None, &|_, _, _, e| e).expect("preview");
    let mut rt = rune::Runtime::new(frame, |el, _| el.clone(), (900., 600.), rune::Env::default());
    rt.frame(0.);
    let elements = rt.elements();
    assert!(elements.iter().any(|e| e.fill == rune::Color::srgb(0x00ff00)), "the switch should still be visible");
    assert!(elements.iter().any(|e| e.fill.r == 1. && e.fill.a > 0. && e.fill.a < 1. && e.rect[2] < 200.), "a faint line in the text colour");
    assert!(!elements.iter().any(|e| e.text.as_deref() == Some("Notifications")));
}

#[test]
fn lod_paint_prunes_subpixel_text_and_keeps_frame_structure() {
    let html = r#"<main style="position:absolute;left:0;top:0;width:400px;height:320px;background:#ffffff;padding:12px">
        <article style="width:180px;height:90px;background:#f1f5f9">
            <h2 style="font-size:14px;margin:0">Card heading</h2>
            <p style="font-size:11px;margin:2px 0">Body copy</p>
            <span style="display:block;width:6px;height:6px;background:#ef4444"></span>
        </article>
        <h1 style="font-size:48px;margin:0">Hero</h1>
    </main>"#;
    let doc = Document::empty("lod", "LOD", 0.0);
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&sheet_model::Transaction::new("seed", plan.operations)).unwrap().document;
    let (styled, layout) = lay_out(&doc, &None, no_images());
    let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, media: &NoMedia, images: no_images(), skip: None, scale: 1.0 };
    let root = paint.roots()[0];

    let full = paint.boxed_with(root, [0.0, 0.0], &|_| None, &|_, _, _, e| e).expect("full");
    let mut rt_full = rune::Runtime::new(full, |el, _| el.clone(), (400.0, 320.0), rune::Env::default());
    rt_full.frame(0.0);
    let full_els = rt_full.elements();

    let coarse = paint.boxed_lod(root, [0.0, 0.0], 0.12, &|_| None, &|_, _, _, e| e).expect("lod");
    let mut rt_lod = rune::Runtime::new(coarse, |el, _| el.clone(), (400.0, 320.0), rune::Env::default());
    rt_lod.frame(0.0);
    let lod_els = rt_lod.elements();

    assert!(lod_els.len() < full_els.len(), "LOD should emit fewer elements ({} vs {})", lod_els.len(), full_els.len());
    assert!(lod_els.iter().any(|e| e.text.as_deref() == Some("Hero")), "large 48px display text stays visible at 0.12 LOD");
    assert!(!lod_els.iter().any(|e| e.text.as_deref() == Some("Card heading")), "sub-pixel 14px text is pruned at 0.12 LOD");
    assert!(!lod_els.iter().any(|e| e.text.as_deref() == Some("Body copy")), "sub-pixel 11px text is pruned at 0.12 LOD");

    let tier = canvas_lod(0.093, 500).expect("overview");
    let overview = paint.boxed_lod(root, [0.; 2], tier, &|_| None, &|_, _, _, e| e).expect("overview frame");
    let mut rt = rune::Runtime::new(overview, |el, _| el.clone(), (400., 320.), rune::Env::default());
    rt.frame(0.);
    assert!(rt.elements().len() < lod_els.len(), "skip tiny text hints in the full-page overview");
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Hero")));
}

#[test]
fn right_to_left_rows_grids_alignment_and_isolates_match_the_browser() {
    fonts::register();
    let doc = Document::empty("d", "D", 0.0);
    let html = r#"<style>
.rr{width:760px;box-sizing:border-box;display:flex;flex-direction:column;gap:12px;padding:24px;font-family:Arial, sans-serif;font-size:16px;line-height:1.4}
.rr p{margin:0}
.rr-box{width:360px;box-sizing:border-box;padding:8px;border:1px solid #bbb}
.rr-row{display:flex;gap:8px}
.rr-grid{display:grid;grid-template-columns:repeat(3,1fr);gap:8px}
.rr-cell{padding:4px 12px;text-align:center}
</style>
<main class="rr">
  <div class="rr-box"><div class="rr-row" dir="rtl"><span class="rr-cell">a1</span><span class="rr-cell">a2</span><span class="rr-cell">a3</span></div></div>
  <div class="rr-box"><div class="rr-grid" style="direction:rtl"><span class="rr-cell">b1</span><span class="rr-cell">b2</span><span class="rr-cell">b3</span></div></div>
  <div class="rr-box"><div class="rr-row" style="direction:rtl"><span class="rr-cell">c1</span><span class="rr-cell">c2</span><span class="rr-cell" style="margin-inline-start:auto">c3</span></div></div>
  <div class="rr-box"><p style="direction:rtl;text-align:right">שלום עולם</p></div>
  <div class="rr-box"><p style="direction:rtl;text-align:left">עולם שלום</p></div>
  <div class="rr-box"><p style="direction:rtl;text-align:start">₪1,832,000</p></div>
  <div class="rr-box"><p>שלום רב</p></div>
  <div class="rr-box"><p style="direction:rtl">שינוי <span style="unicode-bidi:isolate;direction:ltr">+₪72,000</span> השבוע</p></div>
</main>"#;
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&sheet_model::Transaction::new("Fixture", import.operations)).expect("apply").document;
    let (_, layout) = lay_out_in(&doc, &None, (1000.0, 1000.0), no_images());
    let text = |s: &str| layout.boxes.iter().find_map(|b| match &b.content {
        sheet_layout::Content::Text(run) if run.text.contains(s) => Some((run.as_ref(), b.rect)),
        _ => None,
    }).unwrap_or_else(|| panic!("text {s}"));
    let x = |s: &str| text(s).1[0];
    // A right-to-left flex row and grid put their first item at the right.
    assert!(x("a1") > x("a2") && x("a2") > x("a3"), "row {} {} {}", x("a1"), x("a2"), x("a3"));
    assert!(x("b1") > x("b2") && x("b2") > x("b3"), "grid {} {} {}", x("b1"), x("b2"), x("b3"));
    // `margin-inline-start: auto` is the left margin right to left: c3 goes to the left edge.
    assert!(x("c3") < x("c2") && x("c2") < x("c1"));
    assert!(x("a3") - x("c3") > 4.0, "c3 {} left of a3 {}", x("c3"), x("a3"));
    // Ink of a paragraph, from the shaped glyphs, inside its box.
    let ink = |s: &str| {
        let (run, rect) = text(s);
        let boxes = text_host::review_text_boxes(run, [rect[2], rect[3]], 0, run.text.len());
        let left = boxes.iter().map(|b| b[0]).fold(f32::MAX, f32::min);
        let right = boxes.iter().map(|b| b[0] + b[2]).fold(f32::MIN, f32::max);
        (left, right, rect[2])
    };
    let (left, right, width) = ink("שלום עולם");
    assert!(width - right < 2.0 && left > 40.0, "right-aligned Hebrew at the right: {left}..{right} of {width}");
    let (left, right, width) = ink("עולם שלום");
    assert!(left < 2.0 && width - right > 40.0, "left-aligned Hebrew at the left: {left}..{right} of {width}");
    let (left, right, width) = ink("₪1,832,000");
    assert!(width - right < 2.0 && left > 40.0, "start of a right-to-left line is its right: {left}..{right} of {width}");
    let (left, right, width) = ink("שלום רב");
    assert!(left < 2.0 && width - right > 40.0, "Hebrew in a left-to-right box starts at the left: {left}..{right} of {width}");
    // The isolated span keeps its own order: `+` stays left of the digits it signs.
    let (run, rect) = text("+₪72,000");
    assert_eq!(run.direction, sheet_css::style::Direction::Rtl);
    assert!(run.text.contains('\u{2066}') && run.text.contains('\u{2069}'), "{:?}", run.text);
    let at = |needle: &str| {
        let start = run.text.find(needle).expect("needle");
        text_host::review_text_boxes(run, [rect[2], rect[3]], start, start + needle.len())[0][0]
    };
    assert!(at("+") < at("72"), "+ at {} and 72 at {}", at("+"), at("72"));
    // The Hebrew word before the span is at the right, the one after it at the left.
    assert!(at("שינוי") > at("72") && at("השבוע") < at("+"));
    // Editable SVG keeps the paragraph direction its lines were placed with.
    let svg = crate::vector::svg(Arc::new(doc), &opts(None, 1.0)).expect("svg").svg;
    assert!(svg.contains(r#"direction="rtl" unicode-bidi="embed" text-anchor="end""#));
}

#[test]
fn plaintext_paragraphs_take_their_own_direction_and_overrides_survive_line_breaks() {
    fonts::register();
    let doc = Document::empty("d", "D", 0.0);
    let html = "<p style='width:300px;margin:0;unicode-bidi:plaintext'>abc<br><br>שלום</p>\
        <p style='width:300px;margin:0'>abc<br><br>שלום</p>\
        <p style='width:300px;margin:0;direction:rtl;unicode-bidi:bidi-override'>abc<br>def</p>";
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&sheet_model::Transaction::new("Fixture", import.operations)).expect("apply").document;
    let (_, layout) = lay_out_in(&doc, &None, (1000.0, 1000.0), no_images());
    let height = |i: usize| layout.boxes[layout.by_node[&doc.roots[i]]].rect[3];
    assert!((height(0) - height(1)).abs() < 0.5, "an empty paragraph keeps its line: {} vs {}", height(0), height(1));
    let runs: Vec<_> = layout.boxes.iter().filter_map(|b| match &b.content {
        sheet_layout::Content::Text(run) => Some((run.as_ref(), b.rect)),
        _ => None,
    }).collect();
    let hebrew = runs.iter().find(|(r, _)| r.text == "שלום").expect("own paragraph");
    assert_eq!(hebrew.0.direction, sheet_css::style::Direction::Rtl);
    let abc = runs.iter().find(|(r, _)| r.text == "abc").expect("own paragraph");
    assert_eq!(abc.0.direction, sheet_css::style::Direction::Ltr);
    let (over, _) = runs.iter().find(|(r, _)| r.text.contains("def")).expect("override");
    assert_eq!(over.text, "\u{202E}abc\n\u{202E}def\u{202C}");
}

#[test]
fn webp_encode_keeps_rgba_and_starts_with_riff_webp() {
    // Checker of opaque red and fully transparent green; WebP must keep alpha.
    let mut rgba = Vec::with_capacity(4 * 4 * 4);
    for y in 0..4 {
        for x in 0..4 {
            if (x + y) % 2 == 0 {
                rgba.extend_from_slice(&[255, 0, 0, 255]);
            } else {
                rgba.extend_from_slice(&[0, 255, 0, 0]);
            }
        }
    }
    let bytes = capture::encode(&rgba, 4, 4, ImageFormat::Webp).expect("webp");
    assert!(bytes.starts_with(b"RIFF"), "WebP container starts with RIFF");
    assert_eq!(&bytes[8..12], b"WEBP");
    let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::WebP)
        .expect("decode webp")
        .into_rgba8();
    assert_eq!(decoded.dimensions(), (4, 4));
    // Lossy quality 88 may nudge RGB by a few levels; alpha must still distinguish opaque vs clear.
    assert!(near(decoded.get_pixel(0, 0), [255, 0, 0]));
    assert_eq!(decoded.get_pixel(0, 0).0[3], 255);
    assert!(decoded.get_pixel(1, 0).0[3] < 16, "transparent samples stay near-transparent, got {:?}", decoded.get_pixel(1, 0).0);
}

/// Page 1 or an added page with three frames: `a`, `b` overlapping its right edge, and `c` far away.
fn pictured_frames(added: bool) -> (Document, Vec<String>) {
    use sheet_model::frames::{PageSpec, page_node};
    let frame = |left: i32, asset: &str| format!(
        "<div style='position:absolute;left:{left}px;top:0;width:40px;height:40px'><img src='asset:{asset}' style='display:block'></div>");
    let doc = Document::empty("shots", "Shots", 0.0);
    let html = [frame(0, "a"), frame(30, "b"), frame(500, "c")].concat();
    let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("frames");
    let mut doc = doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("insert").document;
    let frames = doc.visible_roots(&None);
    if added {
        let page = page_node(PageSpec { name: "Two", order: 9000., width: 900., height: 700., background: None, open: true });
        let id = page.id().to_owned();
        let mut ops = vec![sheet_model::Operation::NodeInsert { node: page }];
        ops.extend(frames.iter().enumerate().map(|(i, f)| sheet_model::Operation::NodeMove { id: f.clone(), parent_id: Some(id.clone()), order: i as f64 }));
        doc = doc.apply(&sheet_model::Transaction::new("Page", ops)).expect("page").document;
    }
    (doc, frames)
}

fn picture_store() -> Images {
    Images::new(Arc::new(|id| {
        let color = match id { "a" => [255, 0, 0, 255], "b" => [0, 0, 255, 255], _ => [0, 255, 0, 255] };
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(40, 40, image::Rgba(color)).write_to(&mut png, image::ImageFormat::Png).ok()?;
        Some(png.into_inner())
    }), false)
}

#[test]
fn a_frame_capture_decodes_only_the_pictures_it_shows() {
    for added in [false, true] {
        let (doc, frames) = pictured_frames(added);
        let images = picture_store();
        let options = CaptureOptions { images: &images, ..opts(Some(&frames[0]), 1.0) };
        let Some(shot) = capture_or_skip(doc, &options) else { return };
        let image = decode(&shot);
        assert_eq!(image.dimensions(), (40, 40));
        assert!(near(image.get_pixel(10, 20), [255, 0, 0]));
        assert!(near(image.get_pixel(35, 20), [0, 0, 255]), "an overlapping frame still shows");
        assert_eq!(images.len(), 2, "the far frame is measured, not decoded (added page: {added})");
    }
}

#[test]
fn laying_out_measures_pictures_without_decoding_them() {
    let (doc, _) = pictured_frames(true);
    let page = doc.roots.iter().find(|id| doc.is_page_node(id)).cloned();
    let images = picture_store();
    let (_, layout) = lay_out(&doc, &page, &images);
    assert!(images.is_empty());
    let sized = layout.boxes.iter().filter(|b| matches!(b.content, sheet_layout::Content::Image { .. }) && b.rect[2..] == [40.0, 40.0]).count();
    assert_eq!(sized, 3);
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = reads.clone();
    let broken = Images::new(Arc::new(move |_| {
        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(b"not a picture".to_vec())
    }), false);
    assert!(broken.natural_size("asset:x").is_none());
    assert_eq!(reads.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert!(broken.error("asset:x").is_some(), "a picture that cannot be measured is reported as failed");
}

#[test]
fn a_clipped_offscreen_frame_is_skipped_by_single_frame_capture() {
    let frame = |left: i32, asset: &str| format!(
        "<div style='position:absolute;overflow:hidden;left:{left}px;top:0;width:40px;height:40px'><img src='asset:{asset}' style='display:block'></div>");
    let doc = Document::empty("shots", "Shots", 0.0);
    let html = [frame(0, "a"), frame(30, "b"), frame(500, "c")].concat();
    let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("frames");
    let doc = doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("insert").document;
    let frames = doc.visible_roots(&None);
    let read_c = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = read_c.clone();
    let images = Images::new(Arc::new(move |id| {
        if id == "c" { flag.store(true, std::sync::atomic::Ordering::Relaxed); }
        let color = match id { "a" => [255, 0, 0, 255], "b" => [0, 0, 255, 255], _ => [0, 255, 0, 255] };
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(40, 40, image::Rgba(color)).write_to(&mut png, image::ImageFormat::Png).ok()?;
        Some(png.into_inner())
    }), false);
    let options = CaptureOptions { images: &images, ..opts(Some(&frames[0]), 1.0) };
    let Some(shot) = capture_or_skip(doc, &options) else { return };
    let image = decode(&shot);
    assert_eq!(image.dimensions(), (40, 40));
    assert!(near(image.get_pixel(10, 20), [255, 0, 0]));
    assert!(near(image.get_pixel(35, 20), [0, 0, 255]), "an overlapping frame still shows");
    assert!(!read_c.load(std::sync::atomic::Ordering::Relaxed), "an offscreen clipped frame is not even measured");
}

#[test]
fn clipped_frame_rect_rejects_unbounded_styles_and_default_box_tags() {
    let parse = |html: &str| {
        let doc = Document::empty("clip", "Clip", 0.0);
        let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("html");
        let doc = doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("insert").document;
        let id = doc.visible_roots(&None)[0].clone();
        doc.element(&id).cloned().expect("element")
    };
    let rect = |html: &str| crate::capture::clipped_frame_rect(&parse(html));
    let frame = |tag: &str, extra: &str| {
        format!("<{tag} style='position:absolute;overflow:hidden;left:500px;top:0;width:40px;height:40px;{extra}'></{tag}>")
    };
    assert_eq!(rect(&frame("div", "")), Some([500.0, 0.0, 40.0, 40.0]));
    assert_eq!(rect(&frame("div", "overflow-x:visible;overflow-y:visible")), None);
    assert_eq!(rect(&frame("div", "overflow-x:visible")), None);
    assert_eq!(rect("<div style='position:absolute;overflow:hidden !important;overflow-x:visible;left:500px;top:0;width:40px;height:40px'></div>"), Some([500.0, 0.0, 40.0, 40.0]));
    assert_eq!(rect(&frame("div", "margin-inline-start:-600px")), None);
    assert_eq!(rect(&frame("div", "padding-block:10px")), None);
    assert_eq!(rect(&frame("div", "border-inline:2px solid red")), None);
    assert_eq!(rect(&frame("div", "inline-size:600px")), None);
    assert_eq!(rect(&frame("div", "inset-inline:0")), None);
    assert_eq!(rect(&frame("div", "writing-mode:vertical-rl")), None);
    assert_eq!(rect(&frame("div", "direction:rtl")), None);
    assert_eq!(rect(&frame("div", "clip-path:inset(0)")), None);
    assert_eq!(rect(&frame("p", "")), None);
    assert_eq!(rect(&frame("h1", "")), None);
}

#[test]
fn a_scaled_preview_decodes_images_at_output_size() {
    let doc = Document::empty("scale", "Scale", 0.0);
    let html = "<div style='position:absolute;left:0;top:0;width:200px;height:100px'>\
        <img src='asset:big' style='display:block;width:200px;height:100px'>\
        <img src='asset:missing' style='position:absolute;left:0;top:0;width:20px;height:20px'>\
    </div>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("frame");
    let doc = Arc::new(doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("insert").document);
    let frame = doc.visible_roots(&None)[0].clone();
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = reads.clone();
    let images = Images::new(Arc::new(move |id| {
        if id != "big" { return None; }
        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(400, 200, image::Rgba([20, 120, 220, 255]))
            .write_to(&mut png, image::ImageFormat::Png).ok()?;
        Some(png.into_inner())
    }), false);
    let options = CaptureOptions { images: &images, ..opts(Some(&frame), 1.0) };
    let request = crate::capture::PreviewOptions::new(0.5, None, None).expect("options");
    let shot = match crate::capture::preview(doc.clone(), &options, request) {
        Ok(shot) => shot,
        Err(CaptureError::Gpu(e)) if std::env::var("RUNE_ALLOW_NO_GPU").is_ok() => {
            eprintln!("skipping: no GPU ({e})");
            return;
        }
        Err(e) => panic!("preview failed: {e}"),
    };
    assert_eq!((shot.image.width, shot.image.height), (100, 50));
    assert_eq!(shot.skipped_images.len(), 1);
    assert_eq!(shot.skipped_images[0].reason, "missing");
    let reads_after_preview = reads.load(std::sync::atomic::Ordering::Relaxed);
    let decoded = images.thumb("asset:big", 100).expect("decoded at preview side");
    assert_eq!(decoded.size(), (100, 50));
    assert_eq!(reads.load(std::sync::atomic::Ordering::Relaxed), reads_after_preview, "preview already cached the 100px decode");

    // Export previews must not apply the preview decode limit.
    let export_reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let export_count = export_reads.clone();
    let export_images = Images::new(Arc::new(move |id| {
        if id != "big" { return None; }
        export_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(400, 200, image::Rgba([20, 120, 220, 255]))
            .write_to(&mut png, image::ImageFormat::Png).ok()?;
        Some(png.into_inner())
    }), false);
    let export_opts = CaptureOptions { images: &export_images, ..opts(Some(&frame), 1.0) };
    match crate::capture::preview(doc, &export_opts, crate::capture::PreviewOptions::for_export()) {
        Ok(_) => {}
        Err(CaptureError::Gpu(e)) if std::env::var("RUNE_ALLOW_NO_GPU").is_ok() => {
            eprintln!("skipping: no GPU ({e})");
            return;
        }
        Err(e) => panic!("export preview failed: {e}"),
    }
    let reads_after_export = export_reads.load(std::sync::atomic::Ordering::Relaxed);
    let full = export_images.get("asset:big").expect("decoded at full size");
    assert_eq!(full.0.size(), (400, 200));
    assert_eq!(export_reads.load(std::sync::atomic::Ordering::Relaxed), reads_after_export, "export already cached the full-size decode");
}

#[test]
fn webp_capture_matches_png_bounds_when_gpu_is_available() {
    let mut opts = opts(Some("b"), 1.0);
    opts.format = ImageFormat::Webp;
    let Some(shot) = capture_or_skip(doc(), &opts) else { return };
    assert_eq!(shot.format, ImageFormat::Webp);
    assert!(shot.bytes.starts_with(b"RIFF"));
    assert_eq!(&shot.bytes[8..12], b"WEBP");
    let image = decode(&shot);
    assert_eq!(image.dimensions(), (40, 40));
    assert!(image.pixels().all(|p| near(p, [0, 0, 255])));
}

#[test]
fn layer_captures_keep_transparency_but_pages_stages_and_jpg_stay_opaque() {
    let html = r#"<div style="position:absolute;left:0;top:0;width:80px;height:40px"><div style="width:40px;height:40px;background:#ff0000"></div></div>"#;
    let empty = Document::empty("alpha", "Alpha", 0.0);
    let plan = empty.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = empty.apply(&sheet_model::Transaction::new("seed", plan.operations)).expect("insert").document;
    let root = doc.ordered_roots()[0].clone();
    let shot = |doc: &Document, root: Option<&str>, format| {
        let options = CaptureOptions { format, ..opts(root, 1.0) };
        capture_or_skip(doc.clone(), &options).map(|shot| decode(&shot))
    };
    for format in [ImageFormat::Png, ImageFormat::Webp] {
        let Some(image) = shot(&doc, Some(&root), format) else { return };
        assert_eq!(image.dimensions(), (80, 40));
        assert!(near(image.get_pixel(10, 20), [255, 0, 0]));
        assert_eq!(image.get_pixel(10, 20).0[3], 255);
        assert_eq!(image.get_pixel(70, 20).0[3], 0, "{format:?} keeps the empty half clear");
        let Some(page) = shot(&doc, None, format) else { return };
        assert_eq!(page.get_pixel(70, 20).0[3], 255, "{format:?} pages keep their backdrop");
    }
    let Some(jpg) = shot(&doc, Some(&root), ImageFormat::Jpeg) else { return };
    assert!(near(jpg.get_pixel(70, 20), [255, 255, 255]));

    let mut staged = doc;
    staged.metadata.stage_colors = Some([(sheet_model::STAGE_MAIN_KEY.to_owned(), "#00ff00".to_owned())].into());
    let Some(image) = shot(&staged, Some(&root), ImageFormat::Webp) else { return };
    assert!(near(image.get_pixel(70, 20), [0, 255, 0]));
    assert_eq!(image.get_pixel(70, 20).0[3], 255);
}

fn background_tiles(extra: &str, images: &Images) -> Vec<[f32; 4]> {
    let html = format!(
        r#"<div style="position:absolute;left:0;top:0;width:200px;height:120px;{extra}"></div>"#
    );
    let doc = Document::empty("tiles", "Tiles", 0.0);
    let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("seed", plan.operations)).expect("insert").document;
    let (styled, layout) = lay_out(&doc, &None, no_images());
    let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, media: &NoMedia, images, skip: None, scale: 1.0 };
    let root = paint.roots()[0];
    let box_el = paint.boxed_with(root, [0.0, 0.0], &|_| None, &|_, _, _, e| e).expect("painted box");
    let layer = box_el.children.first().expect("a background layer");
    layer.children.iter().map(|tile| {
        let inset = tile.style.inset();
        let size = tile.style.size();
        [
            inset.left.resolve_to_option(Some(0.0)).expect("tile x"),
            inset.top.resolve_to_option(Some(0.0)).expect("tile y"),
            size.width.into_raw().resolve_to_option(Some(0.0)).expect("tile width"),
            size.height.into_raw().resolve_to_option(Some(0.0)).expect("tile height"),
        ]
    }).collect()
}

#[test]
fn background_repeat_stops_a_sized_gradient_layer_from_covering_the_box() {
    let layer = "background-image:linear-gradient(0deg,#ff0000,#0000ff);background-size:40px 40px";
    let repeat = background_tiles(&format!("{layer};background-repeat:repeat"), no_images());
    assert_eq!(repeat.len(), 15, "a repeating 40px tile covers the 200×120 box 5×3");
    assert_eq!(repeat[0], [0.0, 0.0, 40.0, 40.0]);
    assert_eq!(repeat[14], [160.0, 80.0, 40.0, 40.0]);

    let none = background_tiles(&format!("{layer};background-repeat:no-repeat"), no_images());
    assert_eq!(none, vec![[0.0, 0.0, 40.0, 40.0]], "a no-repeat layer paints one tile at its position");

    let across = background_tiles(&format!("{layer};background-repeat:repeat-x"), no_images());
    assert_eq!(across.len(), 5, "repeat-x tiles the width only");
    assert!(across.iter().all(|t| t[1] == 0.0 && t[3] == 40.0), "repeat-x keeps one row: {across:?}");

    let down = background_tiles(&format!("{layer};background-repeat:repeat-y"), no_images());
    assert_eq!(down.len(), 3, "repeat-y tiles the height only");
    assert!(down.iter().all(|t| t[0] == 0.0 && t[2] == 40.0), "repeat-y keeps one column: {down:?}");
}

#[test]
fn background_repeat_keeps_a_no_repeat_image_on_its_own_tile() {
    use std::sync::Arc;
    let mut png = std::io::Cursor::new(Vec::new());
    let pixels = image::RgbaImage::from_raw(100, 20, [255, 0, 0, 255].repeat(2_000)).expect("pixels");
    pixels.write_to(&mut png, image::ImageFormat::Png).expect("png");
    let png = png.into_inner();
    let store = Images::new(Arc::new(move |_| Some(png.clone())), false);
    let layer = "background-image:url(/api/asset/logo)";

    let none = background_tiles(&format!("{layer};background-size:40px 40px;background-repeat:no-repeat"), &store);
    assert_eq!(none, vec![[0.0, 0.0, 40.0, 40.0]], "a no-repeat image paints once at its tile");

    let auto = background_tiles(&format!("{layer};background-repeat:no-repeat"), &store);
    assert_eq!(auto, vec![[0.0, 0.0, 100.0, 20.0]], "an unsized no-repeat image paints once at its own size");

    let across = background_tiles(&format!("{layer};background-repeat:repeat-x"), &store);
    assert_eq!(across.len(), 2, "repeat-x tiles a 100px image across 200px");
    assert!(across.iter().all(|t| t[1] == 0.0 && t[3] == 20.0), "repeat-x keeps one row: {across:?}");
}

#[test]
fn background_size_resolves_percentages_and_auto_for_a_tile() {
    use std::sync::Arc;
    let gradient = |rest: &str| background_tiles(&format!("background-image:linear-gradient(0deg,#ff0000,#0000ff);{rest}"), no_images());
    assert_eq!(gradient("background-size:50% 100%;background-repeat:no-repeat"), vec![[0.0, 0.0, 100.0, 120.0]]);
    assert_eq!(gradient("background-size:100% 1px;background-repeat:no-repeat"), vec![[0.0, 0.0, 200.0, 1.0]], "a hairline is one tile, not the whole box");
    assert_eq!(gradient("background-size:40px;background-repeat:no-repeat"), vec![[0.0, 0.0, 40.0, 120.0]], "a gradient's auto side is the box's");
    assert_eq!(gradient("background-size:min(100%, 40px) calc(50% - 10px);background-repeat:no-repeat"), vec![[0.0, 0.0, 40.0, 50.0]]);

    let mut png = std::io::Cursor::new(Vec::new());
    let pixels = image::RgbaImage::from_raw(100, 20, [255, 0, 0, 255].repeat(2_000)).expect("pixels");
    pixels.write_to(&mut png, image::ImageFormat::Png).expect("png");
    let png = png.into_inner();
    let store = Images::new(Arc::new(move |_| Some(png.clone())), false);
    let image = |size: &str| background_tiles(&format!("background-image:url(/api/asset/logo);background-repeat:no-repeat;background-size:{size}"), &store);
    assert_eq!(image("100% 100%"), vec![[0.0, 0.0, 200.0, 120.0]]);
    assert_eq!(image("50px"), vec![[0.0, 0.0, 50.0, 10.0]], "an image's auto side keeps its proportions");
    assert_eq!(image("auto 40px"), vec![[0.0, 0.0, 200.0, 40.0]]);
}

#[test]
fn hairline_tiles_and_contained_images_repeat() {
    use std::sync::Arc;
    let lines = background_tiles("background-image:linear-gradient(90deg,#ff0000,#0000ff);background-size:100% 1px", no_images());
    assert_eq!((lines.len(), lines[119]), (120, [0.0, 119.0, 200.0, 1.0]));

    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(100, 100, image::Rgba([255, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).expect("png");
    let png = png.into_inner();
    let store = Images::new(Arc::new(move |_| Some(png.clone())), false);
    let across = background_tiles("background-image:url(/api/asset/logo);background-size:contain;background-repeat:repeat-x", &store);
    let across: Vec<_> = across.iter().map(|t| t.map(f32::round)).collect();
    assert_eq!(across, vec![[0.0, 0.0, 120.0, 120.0], [120.0, 0.0, 120.0, 120.0]]);
}

/// The layers one background image of `style` paints in a `w`×`h` box.
fn painted(style: &sheet_css::ComputedStyle, w: f32, h: f32, index: usize) -> Vec<crate::paint::Layer> {
    let fx = style.effects.as_deref().expect("background layers");
    crate::paint::background_layer(&style.background_images()[index], style, w, h, crate::css_geom::inline_padding(style, 0.), fx, index)
}

/// The computed style of one absolutely positioned 260×120 box painted from `decl`.
fn background_style(decl: &str) -> sheet_css::ComputedStyle {
    let doc = Document::empty("bgs", "Backgrounds", 0.);
    let html = format!("<div style=\"position:absolute;left:0;top:0;width:260px;height:120px;{decl}\"></div>");
    let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("bgs", plan.operations)).expect("insert").document;
    let (styled, _) = lay_out(&doc, &None, no_images());
    let root = doc.visible_roots(&None)[0].clone();
    (*styled.nodes[styled.by_id[&root]].style).clone()
}

/// A gradient's colour at `at`, interpolated across its stops the way Rune interpolates them.
fn ramp(stops: &[(f32, rune::Color)], at: f32) -> [f32; 4] {
    let mut list = stops.to_vec();
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    let Some(first) = list.first().copied() else { return [0.; 4] };
    let last = list.last().copied().unwrap_or(first);
    let at = at.clamp(first.0, last.0);
    let mut here = first;
    for stop in &list {
        if stop.0 > at {
            let t = if stop.0 > here.0 { (at - here.0) / (stop.0 - here.0) } else { 1.0 };
            return [
                here.1.r + (stop.1.r - here.1.r) * t,
                here.1.g + (stop.1.g - here.1.g) * t,
                here.1.b + (stop.1.b - here.1.b) * t,
                here.1.a + (stop.1.a - here.1.a) * t,
            ];
        }
        here = *stop;
    }
    [here.1.r, here.1.g, here.1.b, here.1.a]
}

fn only_layer(layers: &[crate::paint::Layer]) -> &crate::paint::Layer {
    match layers {
        [layer] => layer,
        other => panic!("expected one painted layer, got {}", other.len()),
    }
}

#[test]
fn repeating_linear_gradients_tile_their_pattern_across_the_box() {
    let s = background_style("background-image:repeating-linear-gradient(90deg,#111 0 10px,#fff 10px 20px)");
    let layers = painted(&s, 260., 120., 0);
    let crate::paint::Layer::Linear(angle, stops, Some((tw, th)), _) = only_layer(&layers) else {
        panic!("a repeating gradient tiles its own pattern instead of clamping the last stop");
    };
    assert!((angle - std::f32::consts::FRAC_PI_2).abs() < 1e-4, "angle {angle}");
    assert_eq!((*tw, *th), (20., 120.), "one 20px stripe period tiles the box");
    let stripe = ramp(stops, 0.25);
    let gap = ramp(stops, 0.75);
    assert!(stripe[0] < 0.1, "the tile starts dark: {stripe:?}");
    assert!(gap[0] > 0.9, "the tile ends white: {gap:?}");
}

#[test]
fn repeating_radial_gradients_paint_rings_past_the_first_period() {
    let s = background_style("background-image:repeating-radial-gradient(circle at 50% 50%,#111 0 6px,#fff 6px 14px)");
    let layers = painted(&s, 260., 120., 0);
    let radii: Vec<f32> = layers
        .iter()
        .map(|layer| match layer {
            crate::paint::Layer::Radial(_, r, _, None, _) => r[0],
            other => panic!("a repeating radial gradient paints one untitled ring per period: {other:?}"),
        })
        .collect();
    assert!(radii.len() > 8, "rings continue past the first period, got {}", radii.len());
    for pair in radii.windows(2) {
        let step = pair[1] - pair[0];
        assert!(step > 0. && step <= 14.01, "rings sit one 14px period apart: {radii:?}");
    }
    assert!((radii[radii.len() - 1] - 130_f32.hypot(60.)).abs() < 0.01, "rings reach farthest-corner: {radii:?}");
    // Every ring restarts the pattern at its inner edge: dark for 6px, then white for 8px.
    for (ring, layer) in layers.iter().enumerate().skip(1) {
        let crate::paint::Layer::Radial(_, r, stops, _, _) = layer else { panic!("ring {ring}") };
        let inner = ring as f32 * 14. / r[0];
        assert!(ramp(stops, inner - 0.005)[3] < 0.05, "nothing is painted inside ring {ring}");
        assert!(ramp(stops, inner + 0.001)[0] < 0.1, "ring {ring} opens dark");
        assert!(ramp(stops, inner + 3. / r[0])[0] < 0.1, "ring {ring} stays dark for 6px");
        assert!(ramp(stops, inner + 10. / r[0])[0] > 0.9, "ring {ring} turns white 6px in");
    }
}

#[test]
fn background_size_tiles_a_radial_gradient() {
    let s = background_style("background-image:radial-gradient(#111 1.5px,transparent 2px);background-size:16px 16px");
    let layers = painted(&s, 260., 120., 0);
    let crate::paint::Layer::Radial(center, r, _, Some((tw, th)), _) = only_layer(&layers) else {
        panic!("background-size gives the gradient its own tile to repeat");
    };
    assert_eq!((*tw, *th), (16., 16.), "the dot grid repeats a 16px tile");
    assert_eq!(*center, [0.5, 0.5]);
    let corner = 8. * std::f32::consts::SQRT_2;
    assert!((r[0] - corner).abs() < 0.01, "farthest-corner radius of the 16px tile: {r:?}");
}

#[test]
fn one_background_size_tiles_every_background_layer() {
    let s = background_style(
        "background-image:linear-gradient(90deg,#2563eb 3px,transparent 3px),linear-gradient(#22c55e 3px,transparent 3px);background-size:20px 20px",
    );
    assert_eq!(s.effects.as_deref().map(|fx| fx.background_images.len()), Some(2));
    for index in 0..2 {
        let layers = painted(&s, 260., 120., index);
        let crate::paint::Layer::Linear(_, _, Some((tw, th)), _) = only_layer(&layers) else {
            panic!("layer {index} takes the background-size one layer up");
        };
        assert_eq!((*tw, *th), (20., 20.), "layer {index} paints a 20px tile");
    }
}

#[test]
fn a_repeating_linear_gradient_keeps_its_phase_and_slope_across_tiles() {
    // Browsers measure `0deg` from the bottom edge, which a 120px box does not reach in whole 50px tiles.
    let s = background_style("background-image:repeating-linear-gradient(0deg,#000 0 25px,#fff 25px 50px)");
    let layers = painted(&s, 260., 120., 0);
    let crate::paint::Layer::Linear(_, stops, Some((_, th)), _) = only_layer(&layers) else { panic!("tiled") };
    assert_eq!(*th, 50.);
    // The first tile's bottom is y=50, 70px up the line: 20px into the second period.
    assert!(ramp(stops, 2. / 50.)[0] < 0.1, "still dark 22px into the period: {stops:?}");
    assert!(ramp(stops, 15. / 50.)[0] > 0.9, "white 35px into the period: {stops:?}");
    assert!(ramp(stops, 40. / 50.)[0] < 0.1, "dark again in the next period: {stops:?}");

    // A pattern whose first stop is not at 0 repeats backwards from it too.
    let s = background_style("background-image:repeating-linear-gradient(90deg,#000 5px,#fff 15px)");
    let layers = painted(&s, 260., 120., 0);
    let crate::paint::Layer::Linear(_, stops, Some((tw, _)), _) = only_layer(&layers) else { panic!("tiled") };
    assert!((tw - 10.).abs() < 0.001, "one 10px period: {tw}");
    assert!((ramp(stops, 0.001)[0] - ramp(stops, 0.999)[0]).abs() < 0.02, "tiles join: {stops:?}");
    assert!(ramp(stops, 0.49)[0] > 0.9 && ramp(stops, 0.51)[0] < 0.1, "the pattern restarts at 5px: {stops:?}");
}

#[test]
fn translucent_repeating_rings_do_not_stack_and_keep_their_phase() {
    let s = background_style("background-image:repeating-radial-gradient(circle,rgba(0,0,0,0.5) 5px,rgba(255,255,255,0.5) 15px)");
    let layers = painted(&s, 260., 120., 0);
    let alpha_at = |x: f32| -> Vec<[f32; 4]> {
        layers.iter().filter_map(|layer| {
            let crate::paint::Layer::Radial(_, r, stops, _, _) = layer else { panic!("ring") };
            // Past its radius a gradient clamps to its last stop.
            let c = if x >= r[0] { let c = stops.last()?.1; [c.r, c.g, c.b, c.a] } else { ramp(stops, x / r[0]) };
            (c[3] > 0.01).then_some(c)
        }).collect()
    };
    for x in [2., 10., 40., 100.] {
        let painted = alpha_at(x);
        assert_eq!(painted.len(), 1, "one ring paints at {x}px: {painted:?}");
        assert!((painted[0][3] - 0.5).abs() < 0.01);
    }
    assert!(alpha_at(14.)[0][0] > alpha_at(6.)[0][0], "dark at 5px, light at 15px");
    assert!(alpha_at(4.)[0][0] > alpha_at(6.)[0][0], "the centre is the end of the previous period");
}

#[test]
fn svg_writes_out_every_period_of_a_repeating_gradient() {
    let html = r#"<div style="position:absolute;left:0;top:0;width:200px;height:100px;background-image:repeating-linear-gradient(90deg,#111 0 10px,#fff 10px 20px),repeating-radial-gradient(circle,#111 0 6px,#fff 6px 14px)"></div>"#;
    let doc = Document::empty("svg", "Svg", 0.);
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("svg", plan.operations)).expect("insert").document;
    let svg = crate::vector::svg(std::sync::Arc::new(doc), &opts(None, 1.0)).expect("svg").svg;
    assert!(!svg.contains("spreadMethod"), "{svg}");
    let gradient = |tag: &str| svg.split(&format!("<{tag} ")).nth(1).and_then(|rest| rest.split("</").next()).unwrap_or_else(|| panic!("no {tag} in {svg}"));
    // Ten periods of 20px, each with a dark and a light band of two stops.
    let linear = gradient("linearGradient");
    assert!(linear.starts_with(r#"gradientUnits="userSpaceOnUse" x1="0" y1="50" x2="200" y2="50""#), "{linear}");
    assert_eq!(linear.matches("<stop ").count(), 40, "{linear}");
    // Periods of 14px as far as the corner, 111.8px away. The last one is cut in its light band.
    let radial = gradient("radialGradient");
    assert!(radial.contains(r#"r="111.8034""#), "{radial}");
    assert_eq!(radial.matches("<stop ").count(), 32, "{radial}");
}

fn layers_of(decl: &str, w: f32, h: f32) -> Vec<crate::paint::Layer> {
    let s = background_style(decl);
    painted(&s, w, h, 0)
}

/// The colours linear `layers` paint at `x` along their line, bottom first, where not transparent.
fn painted_at(layers: &[crate::paint::Layer], x: f32) -> Vec<[f32; 4]> {
    layers.iter().filter_map(|layer| {
        let crate::paint::Layer::Linear(_, stops, _, _) = layer else { panic!("linear") };
        assert!(stops.len() <= 16, "Rune keeps 16 stops, got {}", stops.len());
        Some(ramp(stops, x)).filter(|c| c[3] > 0.01)
    }).collect()
}

#[test]
fn background_size_keeps_auto_axes_and_counts_none_as_a_layer() {
    let tile = |decl: &str| match only_layer(&layers_of(decl, 260., 120.)) {
        crate::paint::Layer::Linear(_, _, tile, _) | crate::paint::Layer::Radial(_, _, _, tile, _) => *tile,
        other => panic!("{other:?}"),
    };
    let gradient = "background-image:linear-gradient(#000,#fff);background-size";
    assert_eq!(tile(&format!("{gradient}:auto 20px")), Some((260., 20.)));
    assert_eq!(tile(&format!("{gradient}:20px auto")), Some((20., 120.)));
    assert_eq!(tile(&format!("{gradient}:20px")), Some((20., 120.)), "a missing height is auto");
    assert_eq!(tile("background-image:none,radial-gradient(#000,#fff);background-size:20px 20px,auto"), None);
    // One row of 5000 columns is 5000 elements, however little of the tile's height shows.
    let wide = layers_of(&format!("{gradient}:2px 1000000px"), 10_000., 100.);
    assert!(matches!(only_layer(&wide), crate::paint::Layer::Linear(_, _, None, _)));
}

#[test]
fn a_repeating_gradient_uses_its_authored_stops() {
    let layers = layers_of("background-image:repeating-linear-gradient(90deg,#000 -10px,#fff 10px)", 260., 120.);
    let crate::paint::Layer::Linear(_, stops, Some((tw, _)), _) = only_layer(&layers) else { panic!("tiled") };
    assert!((tw - 20.).abs() < 0.001, "{tw}");
    // Rune colours are linear: sRGB mid-grey is 0.214.
    assert!((ramp(stops, 0.)[0] - 0.214).abs() < 0.01, "mid-grey at 0px: {stops:?}");

    // Transparent red contributes no red where the tile cuts the ramp.
    let layers = layers_of("background-image:repeating-linear-gradient(90deg,rgba(255,0,0,0) 5px,#00f 15px)", 260., 120.);
    let edge = painted_at(&layers, 0.)[0];
    assert!(edge[0] < 0.01 && edge[2] > 0.99 && (edge[3] - 0.5).abs() < 0.01, "{edge:?}");
}

#[test]
fn repeating_gradients_with_many_stops_paint_the_whole_line() {
    // Twenty 2px bands: a pattern longer than one Rune gradient holds.
    let bands: Vec<String> = (0..20).map(|i| format!("{} {}px {}px", if i % 2 == 0 { "#000" } else { "#fff" }, i * 2, i * 2 + 2)).collect();
    let layers = layers_of(&format!("background-image:repeating-linear-gradient(90deg,{})", bands.join(",")), 260., 120.);
    let crate::paint::Layer::Linear(_, _, Some((tw, _)), _) = &layers[0] else { panic!("tiled") };
    assert!((tw - 40.).abs() < 0.001 && layers.len() > 1);
    for band in 0..20 {
        let top = *painted_at(&layers, (band as f32 * 2. + 1.) / 40.).last().expect("painted");
        assert!((top[0] - (band % 2) as f32).abs() < 0.05, "band {band}: {top:?}");
    }

    // Patterns too fine for a tile per period still cover the box, within the element limit.
    for (decl, w, h) in [("90deg,#000 0 0.5px,#fff 0.5px 1px", 200., 100.), ("45deg,#000 0 1.5px,#fff 1.5px 3px", 1000., 1000.)] {
        let layers = layers_of(&format!("background-image:repeating-linear-gradient({decl})"), w, h);
        let crate::paint::Layer::Linear(angle, _, Some((tw, th)), _) = &layers[0] else { panic!("{decl} tiles") };
        let tiles = (w / tw).ceil() * (h / th).ceil();
        assert!(tiles as usize * layers.len() <= 4_000, "{decl}: {tiles} tiles of {} layers", layers.len());
        let line = (tw * angle.sin()).abs() + (th * angle.cos()).abs();
        let period = if w < 500. { 1. } else { 3. };
        let whole = (line / period).round();
        assert!((line / period - whole).abs() < 0.01, "{decl}: whole periods");
        // The box's line starts at its bottom edge, the tiles at its top.
        let from = ((h - th) * angle.cos().max(0.) / period).fract();
        for copy in 1..whole as i32 {
            let dark = *painted_at(&layers, (copy as f32 + 0.25 - from) / whole).last().expect("dark");
            let light = *painted_at(&layers, (copy as f32 + 0.75 - from) / whole).last().expect("light");
            assert!(dark[0] < 0.1 && light[0] > 0.9, "{decl} period {copy}: {dark:?} {light:?}");
        }
    }
}

#[test]
fn a_repeating_radial_layer_shares_one_element_budget_with_its_tiles() {
    // A 1000px box of 16px tiles is 3,969 tiles; twelve rings of them would be 47,628 elements
    // from one declaration, so the rings give way to one repeated ramp on the same tile.
    let s = background_style("background-image:repeating-radial-gradient(circle,#000 0 0.5px,#fff 0.5px 1px);background-size:16px 16px");
    let layers = painted(&s, 1000., 1000., 0);
    let side = (1000f32 / 16.).ceil() as usize;
    let total = layers.len() * side * side;
    assert!(total <= 4_000, "one image draws at most the tile budget: {} layers of {side}×{side} tiles", layers.len());
    assert_eq!(layers.len(), 1, "the rings give way instead of warming 3,969 tiles twelve times");

    // A small box still paints its rings, each of them tiled.
    let small = painted(&background_style("background-image:repeating-radial-gradient(circle,#000 0 2px,#fff 2px 4px);background-size:16px 16px"), 260., 120., 0);
    let tiles = 17 * 8;
    assert!(small.len() > 1, "a small box keeps its rings, got {}", small.len());
    assert!(small.len() * tiles <= 4_000, "{} rings of {tiles} tiles", small.len());
}

#[test]
fn background_repeat_applies_to_radial_and_repeating_gradients() {
    let dots = "background-image:radial-gradient(#111,#fff);background-size:40px 40px";
    assert_eq!(background_tiles(dots, no_images()).len(), 15);
    assert_eq!(background_tiles(&format!("{dots};background-repeat:repeat-x"), no_images()).len(), 5);
    assert_eq!(background_tiles(&format!("{dots};background-repeat:no-repeat"), no_images()), vec![[0.0, 0.0, 40.0, 40.0]]);

    let stripes = "background-image:repeating-linear-gradient(90deg,#111 0 10px,#fff 10px 20px);background-repeat:no-repeat";
    assert_eq!(background_tiles(stripes, no_images()).len(), 10, "without a size the pattern still covers the box");
    assert_eq!(background_tiles(&format!("{stripes};background-size:40px 40px"), no_images()), vec![[0.0, 0.0, 40.0, 40.0]]);
}

#[test]
fn svg_gradients_resolve_stop_color_and_transforms_flip_shapes() {
    let html = r##"<div style="width:40px;height:40px;background:#ffffff">
        <svg viewBox="0 0 40 40" width="40" height="40">
            <defs>
                <linearGradient id="warm"><stop offset="0%" stop-color="#ff6600"/><stop offset="100%" stop-color="#ff8800"/></linearGradient>
            </defs>
            <g transform="translate(40 0) scale(-1 1)">
                <rect x="0" y="0" width="20" height="40" fill="url(#warm)"/>
            </g>
        </svg>
    </div>"##;
    let doc = Document::empty("svg-grad", "SvgGrad", 0.);
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("svg-grad", plan.operations)).expect("insert").document;
    let cap = crate::capture(std::sync::Arc::new(doc), &opts(None, 1.0)).expect("capture");
    let img = image::load_from_memory(&cap.bytes).expect("png").to_rgba8();
    // Flipped rect covers x=20..40 (right half) in warm orange, leaving x=0..20 white.
    let left = img.get_pixel(10, 20).0;
    let right = img.get_pixel(30, 20).0;
    assert!(left[0] > 240 && left[1] > 240 && left[2] > 240, "left half should stay white: {left:?}");
    assert!(right[0] > 200 && right[1] > 80 && right[2] < 40, "right half should paint warm orange, not black: {right:?}");
}

#[test]
fn svg_pictures_draw_at_their_own_size_and_keep_outside_references_out() {
    let svg = r##"<?xml version="1.0"?>
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="10 10 40 20"><style>.a{fill:#ff0000}</style>
        <path class="a" d="M10 10h20v20H10z"/><image href="file:///etc/hosts" x="30" y="10" width="20" height="20"/></svg>"##;
    let store = Images::new(Arc::new(move |id| Some(if id == "broken" { b"<svg><path".to_vec() } else { svg.as_bytes().to_vec() })), false);
    let (pixels, size) = store.get("asset:city").expect("drawn");
    assert_eq!((size, pixels.size()), ((40.0, 20.0), (512, 256)));
    let rgba = pixels.rgba();
    let at = |x: usize, y: usize| &rgba[(y * 512 + x) * 4..][..4];
    assert_eq!(at(100, 128), [255, 0, 0, 255]);
    assert_eq!(at(400, 128)[3], 0);
    assert_eq!(store.thumb("asset:city", 64).expect("preview").size(), (64, 32));
    assert!(store.get("asset:broken").is_none());
}

#[test]
fn an_svg_file_is_fetched_once_and_exported_as_it_was_drawn() {
    use std::io::{Read as _, Write as _};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let url = format!("http://{}/logo.svg", listener.local_addr().expect("address"));
    let file = |width: usize| format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="20"><rect width="{width}" height="20" fill="#1450c8"/></svg>"##);
    let requests = Arc::new(AtomicUsize::new(0));
    let served = requests.clone();
    // Each answer is another file, as from a site that has changed in between.
    std::thread::spawn(move || for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let mut request = Vec::new();
        let mut chunk = [0; 512];
        while !request.ends_with(b"\r\n\r\n") {
            match stream.read(&mut chunk) {
                Ok(read) if read > 0 => request.extend_from_slice(&chunk[..read]),
                _ => break,
            }
        }
        let body = file(40 + served.fetch_add(1, Ordering::SeqCst));
        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    });
    let store = Images::new(Arc::new(|_| None), false);
    assert!(store.svg_file(&url).is_none(), "asking for the file doesn't load it");
    assert_eq!(requests.load(Ordering::SeqCst), 0);
    assert_eq!(store.get(&url).expect("drawn").1, (40.0, 20.0));
    for _ in 0..3 {
        assert_eq!(store.svg_file(&url).as_deref(), Some(file(40).as_bytes()));
    }
    // The stores of exports, previews and thumbnails find it where they find the picture.
    for other in [store.synchronous(), store.preview(), store.for_thumbnail(), store.inline_local()] {
        assert!(other.get(&url).is_some());
        assert_eq!(other.svg_file(&url).as_deref(), Some(file(40).as_bytes()));
    }

    let doc = Document::empty("logos", "Logos", 0.);
    let html = format!("<div><img src='{url}'><img src='{url}'><img src='{url}' style='width:80px'></div>");
    let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Logos", plan.operations)).expect("insert").document;
    let svg = crate::vector::svg(Arc::new(doc), &CaptureOptions { images: &store, ..opts(None, 1.0) }).expect("svg").svg;
    assert_eq!(svg.matches(&sheet_db::b64::encode(file(40).as_bytes())).count(), 3, "{svg}");
    assert_eq!(requests.load(Ordering::SeqCst), 1);

    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(2, 1).write_to(&mut png, image::ImageFormat::Png).expect("png");
    let store = Images::new(Arc::new(move |_| Some(png.get_ref().clone())), false);
    assert!(store.get("asset:photo").is_some() && store.svg_file("asset:photo").is_none());
}

/// A source can change between two sizes of it, and each size is loaded on its own. So the file of a
/// picture is the one it was drawn from, and not that of another size.
#[test]
fn the_file_of_a_picture_is_the_one_its_own_size_was_drawn_from() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(2, 1).write_to(&mut png, image::ImageFormat::Png).expect("png");
    let logo = |width: usize| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="20"/>"#).into_bytes();
    // Each load is given the next of these files.
    let store = |files: Vec<Vec<u8>>| {
        let loads = AtomicUsize::new(0);
        Images::web_through(Arc::new(|_| None), move |_| files.get(loads.fetch_add(1, Ordering::SeqCst)).cloned())
    };
    let url = "https://example.com/logo";
    // The preview has a file, and the picture itself is none.
    let images = store(vec![logo(40), png.get_ref().clone()]);
    assert!(images.thumb(url, 64).is_some() && images.svg_file(url).is_none(), "the picture isn't there yet");
    assert_eq!(images.get(url).expect("a picture").1, (2.0, 1.0));
    assert_eq!(images.svg_file(url), None);
    // Where the picture is had from another store, so is its file.
    let shared = store(vec![logo(41), png.into_inner()]);
    let other = shared.for_thumbnail();
    assert!(other.thumb(url, 64).is_some() && other.svg_file(url).is_none());
    assert_eq!(other.get(url).expect("a picture").1, (2.0, 1.0));
    assert_eq!(other.svg_file(url), None);
    // A store that draws small only has the file of what it drew.
    let small = store(vec![logo(43), logo(44)]);
    assert!(small.thumb(url, 32).is_some());
    assert_eq!(small.at_most(32).get(url).expect("drawn").1, (44.0, 20.0));
    assert_eq!(small.at_most(32).svg_file(url), Some(logo(44).into()));
}

#[test]
fn the_first_box_shadow_lies_on_top() {
    let base = Document::empty("shadows", "Shadows", 0.);
    let html = "<main style='position:relative;width:60px;height:40px;background:#fff'><div style='position:absolute;left:5px;top:5px;width:20px;height:20px;box-shadow:10px 0 0 #00f,10px 0 0 #f00'></div></main>";
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = base.apply(&sheet_model::Transaction::new("Shadows", plan.operations)).expect("insert").document;
    let Some(shot) = capture_or_skip(doc, &opts(None, 1.0)) else { return };
    let p = *decode(&shot).get_pixel(30, 15);
    assert!(near(&p, [0, 0, 255]), "{p:?}");
}

#[test]
fn a_line_limit_cuts_its_box_and_puts_the_ellipsis_after_the_last_word_that_fits() {
    use sheet_layout::{Content, Host};
    let cut = |css: &str, text: &str| {
        let doc = Document::empty("cut", "Cut", 0.);
        let html = format!("<p style='margin:0;font:16px/20px Inter;overflow:hidden;{css}'>{text}</p>");
        let import = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let doc = doc.apply(&sheet_model::Transaction::new("Cut", import.operations)).expect("insert").document;
        let (_, layout) = lay_out(&doc, &None, no_images());
        let runs: Vec<_> = layout.boxes.iter().filter_map(|b| match &b.content { Content::Text(run) => Some((run, b.rect)), _ => None }).collect();
        let [(run, [_, _, w, h])] = runs[..] else { panic!("one paragraph, not {} runs", runs.len()) };
        let cut = crate::text_host::cut_to_limit(run, w);
        if let Some(cut) = &cut {
            let (cut_w, cut_h) = RuneHost { images: &|_| None }.measure_text(cut, Some(w));
            assert_eq!(cut_h, h, "{css}: the cut text fills its box");
            assert!(cut_w <= w + 0.5, "{css}: the ellipsis stays inside: {cut_w}");
        }
        (h, cut.map(|run| (run.text, run.spans.iter().map(|s| s.end).max())))
    };
    let clamp = |width: u32, lines: u32| format!("display:-webkit-box;-webkit-box-orient:vertical;width:{width}px;-webkit-line-clamp:{lines}");
    let text = "One two three <b>four internationalization and more</b>";
    let plain = "One two three four internationalization and more";
    assert_eq!(cut(&clamp(120, 2), text), (40.0, Some(("One two three four…".to_owned(), Some(18)))));
    assert_eq!(cut("width:120px;line-clamp:2", text), cut(&clamp(120, 2), text));
    assert_eq!(cut(&clamp(120, 9), text), (80.0, None));
    assert_eq!(cut("width:120px;line-clamp:0", text), (80.0, None));
    // No room for the ellipsis after the word: the line is trimmed for it instead.
    assert_eq!(cut(&clamp(1, 2), "ab cd ef"), (40.0, None));
    // At any width the box is at most `lines` tall and shows the start of the text.
    for width in 20..=400 {
        for lines in 1..=4 {
            let (h, cut) = cut(&clamp(width, lines), text);
            assert!(h <= lines as f32 * 20.0, "{width}px, {lines} lines: {h}");
            if let Some((cut, _)) = cut {
                assert!(plain.starts_with(cut.strip_suffix('…').expect("ellipsis")), "{width}px, {lines} lines: {cut}");
            }
        }
    }
}

#[test]
fn a_line_limit_keeps_blank_lines_taller_lines_and_the_whole_text_for_screen_readers() {
    use sheet_layout::Content;
    let lay = |css: &str, text: &str| {
        let doc = Document::empty("cut", "Cut", 0.);
        let html = format!("<p style='margin:0;font:16px/1.25 Inter;overflow:hidden;width:400px;line-clamp:2;{css}'>{text}</p>");
        let import = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let doc = doc.apply(&sheet_model::Transaction::new("Cut", import.operations)).expect("insert").document;
        let (styled, layout) = lay_out(&doc, &None, no_images());
        let (run, rect) = layout.boxes.iter().find_map(|b| match &b.content { Content::Text(run) => Some((run.clone(), b.rect)), _ => None }).expect("text");
        (doc, styled, layout, run, rect)
    };
    let (.., run, [_, _, w, h]) = lay("", "one<br><br>three");
    assert_eq!(crate::text_host::cut_to_limit(&run, w).expect("cut").text, "one\n…");
    assert_eq!(h, 40.0);
    let (.., [_, _, _, one]) = lay("", "<span style='font-size:60px'>Tall</span>");
    assert_eq!(one, lay("line-clamp:none", "<span style='font-size:60px'>Tall</span>").4[3]);
    let (.., [_, _, _, two]) = lay("", "<span style='font-size:60px'>Tall</span><br>b<br>c");
    assert_eq!(two, 95.0, "a 75px line and a 20px one");
    let (doc, styled, layout, run, _) = lay("width:120px", "One two three four internationalization and more");
    let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, media: &NoMedia, images: no_images(), skip: None, scale: 1.0 };
    let painted = paint.boxed_with(paint.roots()[0], [0.0, 0.0], &|_| None, &|_, _, _, e| e).expect("painted");
    let mut runtime = rune::Runtime::new(painted, |el, _| el.clone(), (400., 100.), rune::Env::default());
    runtime.frame(0.0);
    let tree = format!("{:?}", runtime.accessibility_tree());
    assert!(tree.contains(&run.text), "{tree}");
}

#[test]
fn a_large_svg_picture_reports_its_own_size() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="6000.5" height="3000.25"><rect width="100%" height="100%"/></svg>"##;
    let store = Images::new(Arc::new(move |_| Some(svg.as_bytes().to_vec())), false);
    let (pixels, size) = store.get("asset:wide").expect("drawn");
    assert_eq!((size, pixels.size()), ((6000.5, 3000.25), (2048, 1024)));
}

#[test]
fn a_webkit_box_without_a_line_limit_stays_a_flex_container() {
    let doc = Document::empty("box", "Box", 0.);
    let html = "<div style='display:-webkit-box;width:200px'><div style='width:50px;height:10px'></div><div data-name='second' style='width:50px;height:10px'></div></div>";
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Box", import.operations)).expect("insert").document;
    let (_, layout) = lay_out(&doc, &None, no_images());
    let xs: Vec<_> = layout.boxes.iter().filter(|b| b.rect[2] == 50.0).map(|b| b.rect[0]).collect();
    assert_eq!(xs[1] - xs[0], 50.0);
}

#[test]
fn highlights_follow_the_ellipsis_of_a_centered_line_limit() {
    use sheet_layout::Content;
    let doc = Document::empty("cut", "Cut", 0.);
    let html = "<p style='margin:0;font:16px/20px Inter;text-align:center;overflow:hidden;width:120px;line-clamp:2'>One two three four internationalization and more</p>";
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Cut", import.operations)).expect("insert").document;
    let (_, layout) = lay_out(&doc, &None, no_images());
    let (run, size) = layout.boxes.iter().find_map(|b| match &b.content { Content::Text(run) => Some((run, b.rect)), _ => None }).expect("text");
    let (w, size) = (size[2], [size[2], size[3]]);
    let four = run.text.find("four").expect("four");
    let [[x, _, width, _]] = crate::text_host::review_text_boxes(run, size, four, four + 4)[..] else { panic!("one box") };
    // The second line is "four…", so the room right of the word is wider by the ellipsis.
    let ellipsis = w - (x + width) - x;
    assert!(ellipsis > 8.0, "room for the ellipsis: {ellipsis}");
    // Text the limit hides has no highlight, and doesn't light up the ellipsis.
    let all = crate::text_host::review_text_boxes(run, size, 0, run.text.len());
    let [_, [last_x, _, last_width, _]] = all[..] else { panic!("one box per line: {all:?}") };
    assert_eq!([last_x, last_width], [x, width]);
    assert_eq!(crate::text_host::review_text_boxes(run, size, four + 5, run.text.len()), Vec::<[f32; 4]>::new());
    // Past the ellipsis is the end of the text that shows.
    assert_eq!(crate::text_host::review_text_hits(run, size, [x + 1.0, 30.0], [w, 30.0]), Some([four, four + 4]));
}

/// Draws `tiles` as 40×40 boxes in one row, and reads pixels at (tile, x, y).
fn tiles_or_skip(tiles: &[&str]) -> Option<impl Fn(usize, u32, u32) -> image::Rgba<u8> + use<>> {
    let base = Document::empty("tiles", "Tiles", 0.);
    let row: String = tiles.iter().map(|t| format!("<div style='width:40px;height:40px;position:relative'>{t}</div>")).collect();
    let html = format!("<main style='display:flex;width:{}px;height:40px;background:#fff'>{row}</main>", tiles.len() * 40);
    let plan = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = base.apply(&sheet_model::Transaction::new("Tiles", plan.operations)).expect("insert").document;
    let page = decode(&capture_or_skip(doc, &opts(None, 1.0))?);
    Some(move |tile: usize, x: u32, y: u32| *page.get_pixel(tile as u32 * 40 + x, y))
}

#[test]
fn blend_modes_mix_a_layer_with_what_its_parent_drew() {
    let tile = |mode: &str, ground: &str| format!("<div style='width:40px;height:40px;background:{ground}'><div style='width:30px;height:40px;background:#4080c0;opacity:.5;mix-blend-mode:{mode}'></div></div>");
    // What a browser shows for #4080c0 at half opacity over #c06030.
    let expected = [
        ("multiply", [120, 72, 42]), ("darken", [128, 96, 48]), ("lighten", [192, 112, 120]), ("difference", [160, 64, 96]),
        ("exclusion", [176, 112, 108]), ("overlay", [176, 96, 60]), ("hard-light", [144, 96, 96]), ("soft-light", [180, 96, 60]),
        ("luminosity", [184, 88, 40]),
    ];
    let html: Vec<_> = expected.iter().map(|(mode, _)| tile(mode, "#c06030"))
        // A parent with no color of its own mixes with the one it stands on.
        .chain([format!("<div style='background:#c06030'>{}</div>", tile("difference", "none"))]).collect();
    let Some(at) = tiles_or_skip(&html.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    for (i, (mode, want)) in expected.iter().chain([&("difference", [160, 64, 96])]).enumerate() {
        assert!(near(&at(i, 15, 20), *want), "{mode}: {:?}", at(i, 15, 20));
        assert!(near(&at(i, 36, 20), [192, 96, 48]), "{mode} beside the layer: {:?}", at(i, 36, 20));
    }
}

#[test]
fn backgrounds_mix_with_each_other_and_the_color_below() {
    let tile = |mode: &str| format!("<div style='width:40px;height:40px;background-color:#c06030;background-image:linear-gradient(#4080c0,#4080c0);background-size:30px 40px;background-repeat:no-repeat;background-blend-mode:{mode}'></div>");
    let expected = [
        ("normal", [64, 128, 192]), ("multiply", [48, 48, 36]), ("screen", [208, 176, 204]), ("darken", [64, 96, 48]), ("difference", [128, 32, 144]),
        ("exclusion", [160, 127, 168]), ("overlay", [161, 96, 72]), ("hard-light", [96, 97, 153]), ("luminosity", [189, 93, 45]),
    ];
    let html: Vec<_> = expected.iter().map(|(mode, _)| tile(mode)).collect();
    let Some(at) = tiles_or_skip(&html.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    for (i, (mode, want)) in expected.iter().enumerate() {
        assert!(near(&at(i, 15, 20), *want), "{mode}: {:?}", at(i, 15, 20));
        assert!(near(&at(i, 36, 20), [192, 96, 48]), "{mode} beside the layer: {:?}", at(i, 36, 20));
    }
}

#[test]
fn outlines_clips_masks_filters_and_placed_backgrounds_draw() {
    let picture = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='10' height='10'%3E%3Crect width='10' height='10' fill='%23f00'/%3E%3C/svg%3E".replace('\'', "%27");
    let Some(at) = tiles_or_skip(&[
        "<div style='position:absolute;inset:10px;background:#00f;outline:4px solid #0f0;outline-offset:2px'></div>",
        "<div style='width:40px;height:40px;background:#00f;clip-path:polygon(0 0, 100% 0, 0 100%)'></div>",
        "<div style='width:40px;height:40px;background:#00f;mask-image:linear-gradient(90deg, #000 50%, transparent 50%)'></div>",
        "<div style='width:40px;height:40px;background:#c06030;filter:invert(1)'></div>",
        &format!("<div style='width:40px;height:40px;background-color:#00f;background-image:url(&quot;{picture}&quot;);background-size:10px 10px;background-position:right top;background-repeat:no-repeat'></div>"),
        "<div style='width:40px;height:40px;border-top:6px solid #f00;border-bottom:6px solid #0f0;box-sizing:border-box'></div>",
        // An unfilled box shows its shadow beside it, never through it.
        "<div style='position:absolute;left:5px;top:5px;width:20px;height:20px;box-shadow:10px 10px 0 #00f'></div>",
        "<div style='width:40px;height:40px;background:linear-gradient(in oklch 90deg, #f00, #00f)'></div>",
    ]) else { return };
    let checks: [(usize, u32, u32, [u8; 3]); 16] = [
        (0, 20, 20, [0, 0, 255]), (0, 9, 20, [255, 255, 255]), (0, 6, 20, [0, 255, 0]),
        (1, 8, 8, [0, 0, 255]), (1, 32, 32, [255, 255, 255]),
        (2, 10, 20, [0, 0, 255]), (2, 30, 20, [255, 255, 255]),
        (3, 20, 20, [63, 159, 207]),
        (4, 35, 5, [255, 0, 0]), (4, 5, 5, [0, 0, 255]), (4, 35, 25, [0, 0, 255]),
        (5, 20, 2, [255, 0, 0]), (5, 20, 37, [0, 255, 0]),
        (6, 20, 20, [255, 255, 255]), (6, 30, 30, [0, 0, 255]),
        // The way round through purple, which mixing in sRGB leaves dull.
        (7, 20, 20, [186, 0, 194]),
    ];
    for (tile, x, y, want) in checks {
        assert!(near(&at(tile, x, y), want), "tile {tile} at {x},{y}: {:?}", at(tile, x, y));
    }
}

#[test]
fn svg_layers_draw_gradients_clips_masks_transforms_and_text() {
    let svg = |body: &str| format!("<svg width='40' height='40' viewBox='0 0 40 40' style='display:block'>{body}</svg>");
    let tiles = [
        svg("<defs><linearGradient id='g'><stop offset='.5' stop-color='#f00'/><stop offset='.5' stop-color='#00f'/></linearGradient></defs><rect width='40' height='40' fill='url(#g)'/>"),
        svg("<defs><clipPath id='c'><rect width='20' height='40'/></clipPath></defs><rect width='40' height='40' clip-path='url(#c)' fill='#00f'/>"),
        svg("<g transform='translate(20 0)'><rect width='20' height='40' fill='#00f'/></g>"),
        svg("<text x='2' y='38' font-size='60' font-family='Inter' font-weight='900' fill='#00f'>I</text>"),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    for (tile, x, want) in [(0, 5, [255, 0, 0]), (0, 35, [0, 0, 255]), (1, 10, [0, 0, 255]), (1, 30, [255; 3]), (2, 10, [255; 3]), (2, 30, [0, 0, 255])] {
        assert!(near(&at(tile, x, 20), want), "tile {tile} at {x}: {:?}", at(tile, x, 20));
    }
    assert!((0..40).any(|x| near(&at(3, x, 20), [0, 0, 255])), "SVG text draws at its own size");
}

/// CSS keeps `mask:url(#m)` as an image, and no picture is called that.
#[test]
fn css_masks_of_an_svg_with_the_mask_inside_it() {
    let svg = |css: &str| format!("<svg width='40' height='40' viewBox='0 0 20 20' style='display:block;mask:{css}'><mask id='m'><rect width='10' height='20' fill='#fff'/></mask><rect id='r' width='20' height='20' fill='#00f'/></svg>");
    let tiles = [svg("url(#m)"), svg("none"), svg("url(#gone)"), svg("url(#r)"), svg("linear-gradient(90deg,transparent 50%,#000 50%)"), svg("url(#gone),url(#m)")];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let (blue, white) = ([0, 0, 255], [255; 3]);
    for (tile, left, right) in [(0, blue, white), (1, blue, blue), (2, white, white), (3, white, white), (4, white, blue), (5, blue, white)] {
        assert!(near(&at(tile, 10, 20), left) && near(&at(tile, 30, 20), right), "{}: {:?} {:?}", tiles[tile], at(tile, 10, 20), at(tile, 30, 20));
    }
}

/// Nobody may call a mask that is drawn a missing image, even where something else asks for one.
#[test]
fn a_mask_inside_an_svg_is_no_missing_image() {
    let base = Document::empty("mask", "Mask", 0.);
    let html = "<main style='width:80px;height:40px;background:#fff;display:flex'><svg width='40' height='40' style='mask:url(#m)'><mask id='m'><rect width='20' height='40' fill='#fff'/></mask><rect width='40' height='40'/></svg>\
        <div style='width:40px;height:40px;background:red;mask:url(#m)'></div></main>";
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = base.apply(&sheet_model::Transaction::new("Mask", plan.operations)).expect("insert").document;
    let images = Images::default();
    let request = crate::capture::PreviewOptions::new(1., None, None).expect("options");
    let seen = match crate::capture::preview(Arc::new(doc.clone()), &CaptureOptions { images: &images, ..opts(None, 1.0) }, request) {
        Err(CaptureError::Gpu(_)) if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() => return,
        seen => seen.expect("preview"),
    };
    let missing: Vec<&str> = seen.skipped_images.iter().map(|image| doc.element(&image.node_id).expect("layer").tag.as_str()).collect();
    assert_eq!(missing, ["div"]);
}

/// A shape that a `<use>` draws takes its line from there, and the picture draws four pixels for each.
#[test]
fn lines_that_stay_as_wide_are_as_wide_as_what_uses_them_says() {
    let svg = |body: &str| format!("<svg width='40' height='40' viewBox='0 0 20 20' style='display:block'>{body}</svg>");
    let line = |own: &str| format!("<path id='p' d='M0 10H20' stroke='#f00' vector-effect='non-scaling-stroke' {own}/>");
    // What is in the SVG, and how many pixels its line is wide.
    let cases = [
        (format!("<defs>{}</defs><use href='#p' stroke-width='6'/>", line("")), 6),
        (format!("<defs>{}</defs><use xlink:href='#p' style='stroke-width:6px'/>", line("")), 6),
        (format!("<symbol id='s'>{}</symbol><g stroke-width='6'><use href='#s'/></g>", line("")), 6),
        (format!("<defs>{}</defs><use href='#p'/><use href='#p' stroke-width='10'/>", line("stroke-width='4'")), 4),
        (format!("<defs>{}</defs><use href='#p'/>", line("stroke-width='inherit'")), 1),
        // Not what is around the shape where it is defined, but around what uses it.
        (format!("<defs stroke-width='12'>{}</defs><use href='#p' stroke-width='6'/>", line("")), 6),
        (format!("<defs>{}<g id='q'><use href='#p' stroke-width='6'/></g></defs><use href='#q' stroke-width='12'/>", line("")), 6),
        (format!("<defs>{}<g id='q'><use href='#p'/></g></defs><use href='#q' stroke-width='6'/>", line("")), 6),
        // Two of them, each with its own, one under the other.
        (format!("<defs>{}</defs><use href='#p' stroke-width='2'/><use href='#p' stroke-width='8'/>", line("")), 8),
        // A line next to it that scales: three units are six pixels.
        ("<defs><g id='p' stroke='#f00'><path d='M0 10H20'/><path d='M0 10H20' vector-effect='non-scaling-stroke'/></g></defs><use href='#p' stroke-width='3'/>".to_owned(), 6),
        ("<defs><path id='p' d='M0 10H20' stroke='#f00'/></defs><use href='#p' stroke-width='3' vector-effect='non-scaling-stroke'/>".to_owned(), 6),
        // What uses itself draws nothing more.
        (format!("<g id='g'>{}<use href='#g' stroke-width='6'/></g>", line("")), 1),
    ];
    for cases in cases.chunks(4) {
        let tiles: Vec<String> = cases.iter().map(|(body, _)| svg(body)).collect();
        let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
        for (tile, (body, wide)) in cases.iter().enumerate() {
            // How much of the column is red, in pixels, whatever row its edges fall on.
            let found: f32 = (0..40).map(|y| 1.0 - f32::from(at(tile, 20, y).0[1]) / 255.0).sum();
            assert!((found - *wide as f32).abs() < 0.1, "{body}: {found} and not {wide}");
        }
    }
    // Dashes are measured like the width: twelve pixels on and eight off, from two into the first.
    let dashed = svg(&format!("<defs>{}</defs><use href='#p' stroke-width='6' stroke-dasharray='12 8' stroke-dashoffset='2'/>", line("")));
    let Some(at) = tiles_or_skip(&[&dashed]) else { return };
    for (x, red) in [(1, true), (8, true), (12, false), (16, false), (20, true), (28, true), (32, false), (36, false), (39, true)] {
        assert_eq!(near(&at(0, x, 20), [255, 0, 0]), red, "{x}: {:?}", at(0, x, 20));
        assert!(red || near(&at(0, x, 20), [255; 3]), "{x}: {:?}", at(0, x, 20));
    }
}

/// Each `<use>` with a line of its own draws its own copy, whatever the design itself calls things.
#[test]
fn copies_for_lines_keep_clear_of_the_names_in_the_design() {
    for taken in ["copy0", "copy1", "copy2"] {
        let tile = format!("<svg width='40' height='40' viewBox='0 0 20 20' style='display:block'><defs><rect id='{taken}' width='1' height='1'/>\
            <path id='p' d='M0 0H20' stroke='#f00' vector-effect='non-scaling-stroke'/></defs><use href='#p' y='5' stroke-width='4'/><use href='#p' y='15' stroke-width='12'/></svg>");
        let Some(at) = tiles_or_skip(&[&tile]) else { return };
        let wide = |rows: std::ops::Range<u32>| rows.map(|y| 1.0 - f32::from(at(0, 20, y).0[1]) / 255.0).sum::<f32>();
        assert!((wide(0..20) - 4.0).abs() < 0.1 && (wide(20..40) - 12.0).abs() < 0.1, "{taken}: {} and {}", wide(0..20), wide(20..40));
    }
}

#[test]
fn text_is_filled_outlined_and_turned() {
    let text = |css: &str| format!("<p style='margin:0;width:40px;height:40px;font:900 40px/40px Inter;{css}'>H</p>");
    let tiles = [
        text("color:transparent;background:linear-gradient(90deg,#f00 50%,#00f 50%);background-clip:text"),
        text("color:#ff0;-webkit-text-stroke:4px #00f"),
        text("font-size:20px;line-height:20px;writing-mode:vertical-rl;color:#f00"),
        text("font-size:12px;line-height:20px;text-decoration:underline 4px #00f;text-underline-offset:4px"),
        text("color:#ff0;-webkit-text-stroke:4px #00f;paint-order:stroke"),
        "<p style='margin:0;width:40px;height:40px;font:12px/20px Inter;white-space:pre-wrap;color:#fff;text-decoration:underline 4px #00f'>H<br>H</p>".to_owned(),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let count = |tile: usize, color: [u8; 3], xs: std::ops::Range<u32>| xs.flat_map(|x| (0..40).map(move |y| (x, y))).filter(|&(x, y)| near(&at(tile, x, y), color)).count();
    assert!(count(0, [255, 0, 0], 0..20) > 40 && count(0, [0, 0, 255], 20..40) > 40, "the background fills the letters");
    assert_eq!(count(0, [255, 0, 0], 20..40) + count(0, [0, 0, 255], 0..19), 0);
    assert!(near(&at(0, 20, 3), [255; 3]), "and only the letters");
    assert!(count(1, [0, 0, 255], 0..40) > 60 && count(1, [255, 255, 0], 0..40) > 40, "an outline over the fill");
    assert!(count(4, [255, 255, 0], 0..40) > count(1, [255, 255, 0], 0..40), "letters over their outline keep their weight");
    assert_eq!(count(5, [0, 0, 255], 11..40), 0, "a line ends with its text, not after the break");
    // Vertical text starts at the right edge.
    assert!(count(2, [255, 0, 0], 20..40) > 30 && count(2, [255, 0, 0], 0..20) == 0);
    assert!(count(3, [0, 0, 255], 0..9) >= 4 * 6, "a thick line in its own color");
}

#[test]
fn measured_text_follows_indent_word_spacing_breaks_and_balance() {
    use sheet_layout::Host;
    let size = |css: &str, text: &str| {
        let base = Document::empty("text", "Text", 0.);
        let plan = base.import_html(&format!("<p style='margin:0;font:16px/20px Inter;width:fit-content;{css}'>{text}</p>"), sheet_model::html::Target::Append { parent: None }).expect("markup");
        let doc = base.apply(&sheet_model::Transaction::new("Text", plan.operations)).expect("insert").document;
        let (_, layout) = lay_out(&doc, &None, no_images());
        let b = layout.boxes.iter().find(|b| matches!(b.content, sheet_layout::Content::Text(_))).expect("text").clone();
        let sheet_layout::Content::Text(run) = &b.content else { unreachable!() };
        (b.rect[2], b.rect[3], run.as_ref().clone())
    };
    let plain = size("", "one two three").0;
    assert!((size("text-indent:24px", "one two three").0 - plain - 24.0).abs() < 1.0);
    assert!((size("word-spacing:10px", "one two three").0 - plain - 20.0).abs() < 1.0);
    let word = "Donaudampfschifffahrtsgesellschaft";
    assert_eq!(size("width:100px", word).1, 20.0);
    assert!(size("width:100px;overflow-wrap:anywhere", word).1 > 40.0);
    assert_eq!(size("width:100px;-webkit-line-clamp:2;display:-webkit-box;overflow:hidden", "many short words that take more than two whole lines").1, 40.0);
    // Two lines of about the same length instead of one long and one short.
    let (_, height, run) = size("width:220px;text-wrap:balance", "a heading that wraps onto two lines");
    assert_eq!(height, 40.0);
    let lines: Vec<_> = run.text.split('\n').map(|line| {
        crate::text_host::RuneHost { images: &|_| None }.measure_text(&sheet_layout::TextRun { text: line.into(), ..run.clone() }, None).0
    }).collect();
    assert!(matches!(lines[..], [a, b] if (a - b).abs() < 60.0), "{lines:?} {:?}", run.text);
}
#[test]
fn mixing_leaves_no_edge_around_a_layer() {
    let Some(at) = tiles_or_skip(&[
        "<div style='width:40px;height:40px;background:linear-gradient(#000,#000)'><div style='position:relative;left:10px;top:10px;width:20px;height:20px;background:#e5484d;mix-blend-mode:color-dodge'></div></div>",
    ]) else { return };
    for x in 6..34 {
        assert!(near(&at(0, x, 20), [0, 0, 0]), "{x}: {:?}", at(0, x, 20));
    }
}

#[test]
fn repeating_gradients_and_none_layers_keep_their_place_in_masks_and_mixed_backgrounds() {
    let Some(at) = tiles_or_skip(&[
        // Ten pixels shown, ten hidden.
        "<div style='width:40px;height:40px;background:#f00;mask-image:repeating-linear-gradient(90deg,#000 0 10px,transparent 10px 20px)'></div>",
        "<div style='width:40px;height:40px;background:repeating-linear-gradient(90deg,#f00 0 10px,#00f 10px 20px);background-blend-mode:screen'></div>",
        // The second size and position are the gradient's: `none` is the first layer.
        "<div style='width:40px;height:40px;background-image:none,linear-gradient(#f00,#f00);background-size:40px 40px,10px 10px;background-position:0 0,20px 20px;background-repeat:no-repeat'></div>",
        "<div style='width:40px;height:40px;background-image:repeating-linear-gradient(90deg in oklab,#f00 0 10px,#00f 10px 20px);background-position:5px 0;background-size:40px 40px'></div>",
        "<div style='width:40px;height:40px;background:conic-gradient(#f00 0 50%,#00f 50%) 0 0/20px 20px'></div>",
    ]) else { return };
    let (red, blue, white) = ([255, 0, 0], [0, 0, 255], [255, 255, 255]);
    for (tile, x, y, want) in [
        (0, 5, 20, red), (0, 15, 20, white), (0, 25, 20, red), (0, 35, 20, white),
        (1, 5, 20, red), (1, 15, 20, blue), (1, 25, 20, red), (1, 35, 20, blue),
        (2, 25, 25, red), (2, 5, 5, white), (2, 35, 25, white),
        (3, 2, 20, blue), (3, 10, 20, red), (3, 20, 20, blue), (3, 30, 20, red),
        (4, 15, 10, red), (4, 5, 10, blue), (4, 35, 30, red), (4, 25, 30, blue),
    ] {
        assert!(near(&at(tile, x, y), want), "tile {tile} at {x},{y}: {:?}, not {want:?}", at(tile, x, y));
    }
}

#[test]
fn styled_underlines_stop_before_the_space_that_ends_a_line() {
    use sheet_layout::Content;
    let doc = Document::empty("lines", "Lines", 0.);
    let html = "<p style='margin:0;width:100px;font:16px/20px Inter;text-decoration:underline wavy'>Wavy underline here</p>\
        <p style='margin:0;width:400px;font:16px/20px Inter'>One <span style='text-decoration:underline wavy'>two three</span> four</p>";
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Lines", import.operations)).expect("insert").document;
    let (_, layout) = lay_out(&doc, &None, no_images());
    let lines: Vec<Vec<String>> = layout.boxes.iter().filter_map(|b| match &b.content {
        Content::Text(run) => Some(crate::text_host::decorations(run, b.rect[2], None).iter().map(|d| run.text[d.range()].to_owned()).collect()),
        _ => None,
    }).collect();
    assert_eq!(lines, [vec!["Wavy", "underline", "here"], vec!["two three"]]);
}

/// A shader's picture is loaded, drawn, reported when it can't be, and kept as a use of its asset.
#[test]
fn shaders_draw_the_picture_their_params_name() {
    if sheet_shaders::gpu::cpu_only() || (sheet_shaders::gpu::offscreen_gpu().is_err() && std::env::var_os("RUNE_ALLOW_NO_GPU").is_some()) { return; }
    let mut doc = Document::empty("shader", "Shader", 0.);
    let shader = sheet_shaders::get("image-dithering").expect("shader");
    let mut node = sheet_shaders::node(shader, &sheet_shaders::Options { width: Some(80.), height: Some(80.), at: Some((0., 0.)), ..Default::default() });
    if let sheet_model::Node::Element(e) = &mut node {
        e.attributes.insert(sheet_shaders::PARAMS_ATTRIBUTE.into(), r#"{"image":"/api/asset/red","originalColors":true,"colorSteps":7}"#.into());
    }
    let id = node.id().to_owned();
    doc = doc.apply(&sheet_model::Transaction::new("Insert", vec![sheet_model::Operation::NodeInsert { node }])).expect("insert").document;
    assert_eq!(crate::asset_ids_in(&doc), ["red"]);
    let doc = Arc::new(doc);
    let red = crate::capture::encode_png(&rune::Pixels::from_rgba(8, 8, [220, 20, 20, 255].repeat(64))).expect("png");
    let preview = |images: &Images| {
        let opts = crate::CaptureOptions { root: Some(&id), width: 1440., pixel_ratio: 1., format: crate::ImageFormat::Png, images };
        crate::capture::preview(doc.clone(), &opts, crate::capture::PreviewOptions::new(1., None, None).expect("options")).expect("preview")
    };
    let drawn = preview(&Images::new(Arc::new(move |asset| (asset == "red").then(|| red.clone())), false));
    assert!(drawn.skipped_images.is_empty(), "{:?}", drawn.skipped_images.len());
    let (_, _, rgba) = crate::capture::decode_png(&drawn.image.bytes).expect("decode").to_rgba().expect("pixels");
    let reds = rgba.as_chunks::<4>().0.iter().filter(|p| p[0] > 180 && p[1] < 90 && p[2] < 90).count();
    assert!(reds > 1000, "{reds}");
    let missing = preview(&Images::default());
    assert_eq!(missing.skipped_images.iter().map(|s| s.node_id.as_str()).collect::<Vec<_>>(), [id.as_str()]);
}

#[test]
fn text_spacing_indents_and_balance_count_what_css_counts() {
    use sheet_layout::Content;
    let lay = |html: &str| {
        let base = Document::empty("text", "Text", 0.);
        let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let doc = base.apply(&sheet_model::Transaction::new("Text", plan.operations)).expect("insert").document;
        let (_, layout) = lay_out(&doc, &None, no_images());
        layout.boxes.iter().find_map(|b| match &b.content { Content::Text(run) => Some((b.rect[2], b.rect[3], run.as_ref().clone())), _ => None }).expect("text")
    };
    let fit = |css: &str, text: &str| lay(&format!("<p style='margin:0;font:16px/20px Inter;width:fit-content;{css}'>{text}</p>"));
    // A part of the paragraph can go back to plain word spacing.
    assert_eq!(fit("word-spacing:10px", "<span style='word-spacing:0'>A B</span>").0, fit("", "<span>A B</span>").0);
    // A separator is as large as the text it was written in.
    let (.., run) = fit("", "<span style='font-size:40px'>A </span><span style='font-size:40px'>B</span>");
    assert_eq!(run.text, "A B");
    assert!((0..3).all(|at| run.spans.iter().any(|s| s.size == Some(40.0) && (s.start..s.end).contains(&at))), "{:?}", run.spans);
    // `text-indent: 50%` leaves half of the first line.
    assert_eq!(fit("width:200px", "one two three four").1, 20.0);
    assert_eq!(fit("width:200px;text-indent:50%", "one two three four").1, 40.0);
    assert_eq!(fit("width:200px;text-indent:min(50%, 500px)", "one two three four").1, 40.0);
    assert_eq!(fit("width:200px;text-indent:min(50%, 1px)", "one two three four").1, 20.0);
    // A limit doesn't make balanced lines shorter.
    let heading = "a heading that wraps onto three lines when it is this narrow";
    let free = fit("width:200px;text-wrap:balance", heading).2;
    let limited = fit("width:200px;text-wrap:balance;overflow:hidden;line-clamp:2", heading).2;
    assert!(free.text.contains('\n'));
    assert_eq!(limited.text, free.text);
}

#[test]
fn clip_circles_reach_the_side_they_name() {
    let at = |css: &str| {
        let u = sheet_css::length::Units { em: 16., rem: 16., vw: 0., vh: 0. };
        crate::paint::effect::clip_path(&sheet_css::paint::parse_clip(css, &u).expect(css), 200., 100.).0
    };
    assert!(at("circle(farthest-side at 25% 50%)").contains("a150 150"));
    assert!(at("circle(at 25% 50%)").contains("a50 50"));
    assert!(at("ellipse(farthest-side 10px at 25% 50%)").contains("a150 10"));
}

#[test]
fn missing_pictures_keep_the_color_and_svg_pictures_keep_their_shadow() {
    let Some(at) = tiles_or_skip(&[
        "<div style='width:40px;height:40px;background-color:#f00;background-image:url(asset:missing);background-blend-mode:multiply'></div>",
        "<svg width='40' height='40' viewBox='0 0 40 40' style='display:block;filter:drop-shadow(20px 0 #00f)'><defs><linearGradient id='g'><stop stop-color='#f00'/></linearGradient></defs><rect width='10' height='40' fill='url(#g)'/></svg>",
        "<div style='width:40px;height:40px;background:#f00;mask-image:none,linear-gradient(#000,#000);mask-size:10px 10px,100% 100%;mask-repeat:no-repeat'></div>",
    ]) else { return };
    for (tile, x, want) in [(0, 20, [255, 0, 0]), (1, 5, [255, 0, 0]), (1, 15, [255; 3]), (1, 25, [0, 0, 255]), (2, 30, [255, 0, 0])] {
        assert!(near(&at(tile, x, 20), want), "tile {tile} at {x}: {:?}", at(tile, x, 20));
    }
}

#[test]
fn svg_pictures_inherit_colors_visibility_and_sizes_at_each_shape() {
    let svg = |attributes: &str, body: &str| format!("<svg width='40' height='40' viewBox='0 0 40 40' style='display:block' {attributes}>{body}</svg>");
    let file = |body: &str| format!("<img style='display:block;width:40px;height:40px' src=\"data:image/svg+xml,%3Csvg xmlns=%27http://www.w3.org/2000/svg%27 width=%2740%27 height=%2740%27%3E{body}%3C/svg%3E\">");
    let tiles = [
        svg("fill='currentColor' color='red'", "<g color='blue'><rect width='40' height='40' fill-rule='evenodd'/></g>"),
        svg("", "<g style='visibility:hidden'><rect style='visibility:visible' width='20' height='40' fill='#00f' fill-rule='evenodd'/><rect x='20' width='20' height='40' fill='#f00'/></g>"),
        svg("", "<text x='2' y='38' font-size='30' font-family='Inter' font-weight='900' fill='#00f'><tspan font-size='2em'>I</tspan></text>"),
        file("%3Ctext x=%272%27 y=%2738%27 font-size=%2760%27 font-weight=%27900%27 fill=%27%2300f%27%3EI%3C/text%3E"),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    for (tile, x, want) in [(0, 20, [0, 0, 255]), (1, 10, [0, 0, 255]), (1, 30, [255; 3])] {
        assert!(near(&at(tile, x, 20), want), "tile {tile} at {x}: {:?}", at(tile, x, 20));
    }
    // Letters as tall as the box.
    for tile in [2, 3] {
        assert!((0..40).any(|x| near(&at(tile, x, 5), [0, 0, 255]) && near(&at(tile, x, 30), [0, 0, 255])), "tile {tile}");
    }
}

#[test]
fn missing_pictures_are_clear_layers_that_keep_the_rest() {
    let Some(at) = tiles_or_skip(&[
        "<div style='width:40px;height:40px;background-color:#f00;background-image:linear-gradient(90deg,#0f0 50%,transparent 50%),url(asset:missing);background-blend-mode:normal,multiply'></div>",
        "<div style='width:40px;height:40px;background:#f00;clip-path:circle(25%);mask-image:url(asset:missing)'></div>",
        "<div style='width:40px;height:40px;background:#f00;clip-path:circle(25%);mask-image:url(asset:missing),linear-gradient(#000,#000)'></div>",
    ]) else { return };
    for (tile, x, want) in [(0, 10, [0, 255, 0]), (0, 30, [255, 0, 0]), (1, 20, [255; 3]), (1, 2, [255; 3]), (2, 20, [255, 0, 0]), (2, 2, [255; 3])] {
        assert!(near(&at(tile, x, 20), want), "tile {tile} at {x}: {:?}", at(tile, x, 20));
    }
}

#[test]
fn color_filters_clamp_one_after_another() {
    let tile = |filter: &str| format!("<div style='width:40px;height:40px;background:#fff;filter:{filter}'></div>");
    let filters = [
        ("brightness(2) brightness(.5)", [128; 3]), ("brightness(.5) brightness(2)", [255; 3]), ("invert(1) brightness(.5)", [0; 3]),
        ("brightness(2) opacity(.5) brightness(.5) contrast(3) brightness(2) contrast(2) brightness(.5)", [192; 3]),
        ("brightness(2) brightness(2) brightness(2) brightness(2) brightness(2) brightness(2) brightness(.25)", [64; 3]),
    ];
    let html: Vec<_> = filters.iter().map(|(filter, _)| tile(filter)).collect();
    let Some(at) = tiles_or_skip(&html.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    for (i, (filter, want)) in filters.iter().enumerate() {
        assert!(near(&at(i, 20, 20), *want), "{filter}: {:?}", at(i, 20, 20));
    }
}

#[test]
fn rounded_borders_keep_the_style_of_each_side() {
    let Some(at) = tiles_or_skip(&[
        "<div style='box-sizing:border-box;width:40px;height:40px;border:6px dashed #f00;border-right-color:#00f;border-radius:8px'></div>",
        "<div style='box-sizing:border-box;width:40px;height:40px;border:9px double #f00;border-right-color:#00f;border-radius:12px'></div>",
        "<div style='box-sizing:border-box;width:40px;height:40px;border:6px solid #f00;border-right-color:#00f;border-radius:12px'></div>",
    ]) else { return };
    let red = |tile, x, y| near(&at(tile, x, y), [255, 0, 0]);
    let blue = |tile, x, y| near(&at(tile, x, y), [0, 0, 255]);
    let white = |tile, x, y| near(&at(tile, x, y), [255; 3]);
    assert!((8..32).any(|x| red(0, x, 3)) && (8..32).any(|x| white(0, x, 3)), "dashes along the top");
    assert!((8..32).any(|y| blue(0, 37, y)) && (8..32).any(|y| white(0, 37, y)), "dashes along the right");
    assert!(red(1, 20, 1) && white(1, 20, 4) && red(1, 20, 7) && blue(1, 38, 20) && white(1, 35, 20) && blue(1, 32, 20), "two lines");
    // The colors meet in the middle of the corner, and the line is as wide there.
    assert!(red(2, 20, 3) && blue(2, 37, 20) && red(2, 3, 20) && red(2, 30, 3) && blue(2, 36, 10) && white(2, 38, 1), "a solid ring");
    assert!((0..40).all(|x| !blue(2, x, 1)));
}

/// Paints each of `boxes` on its own white 40 by 40 frame, as the canvas does while it shows all of
/// those frames at `zoom`.
fn frames_at(zoom: f32, boxes: &[&str]) -> Vec<rune::El> {
    let html: String = boxes.iter().enumerate().map(|(i, inside)| {
        format!("<main style='position:absolute;left:{}px;top:0;width:40px;height:40px;background:#fff'>{inside}</main>", i * 60)
    }).collect();
    let base = Document::empty("frames", "Frames", 0.0);
    let plan = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = base.apply(&sheet_model::Transaction::new("Frames", plan.operations)).expect("insert").document;
    let (styled, layout) = lay_out(&doc, &None, no_images());
    let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, images: no_images(), media: &NoMedia, skip: None, scale: 1.0 };
    let roots = paint.roots();
    assert_eq!(roots.len(), boxes.len());
    let lod = canvas_lod(zoom, roots.len());
    assert_eq!(lod.is_some(), zoom < DETAIL_ZOOM, "enough frames for the overview");
    roots.iter().map(|&root| {
        let [x, y, ..] = layout.boxes[root].rect;
        match lod {
            Some(lod) => paint.boxed_lod(root, [x, y], lod, &|_| None, &|_, _, _, e| e),
            None => paint.boxed(root, [x, y], &|_| None),
        }.expect("the frame draws")
    }).collect()
}

#[test]
fn each_border_side_keeps_its_own_color_at_every_zoom() {
    const WHITE: [u8; 3] = [255; 3];
    const RED: [u8; 3] = [230, 57, 70];
    const BLUE: [u8; 3] = [0, 0, 255];
    let boxed = |css: &str| format!("<div style='box-sizing:border-box;width:40px;height:40px;{css}'></div>");
    let kid = "<div style='width:60px;height:60px;margin:-10px;background:#00f'></div>";
    type Look<'a> = (&'a str, String, &'a [(usize, usize, [u8; 3])]);
    let looks: [Look<'_>; 14] = [
        ("tab underline", boxed("border:4px solid transparent;border-bottom-color:#e63946"),
            &[(20, 1, WHITE), (1, 20, WHITE), (38, 20, WHITE), (0, 37, WHITE), (20, 38, RED), (20, 20, WHITE)]),
        ("tab underline over a fill", boxed("background:#00f;border:4px solid transparent;border-bottom-color:#e63946"),
            &[(20, 1, BLUE), (1, 20, BLUE), (38, 20, BLUE), (20, 38, RED), (20, 20, BLUE)]),
        ("spinner", boxed("border:6px solid transparent;border-top-color:#e63946;border-radius:50%"),
            &[(20, 3, RED), (3, 20, WHITE), (36, 20, WHITE), (20, 36, WHITE), (20, 20, WHITE)]),
        ("spinner on a faint ring", boxed("border:6px solid rgba(0,0,255,.2);border-top-color:#e63946;border-radius:50%"),
            &[(20, 3, RED), (3, 20, [204, 204, 255]), (36, 20, [204, 204, 255]), (20, 36, [204, 204, 255]), (20, 20, WHITE)]),
        ("triangle", "<div style='width:0;height:0;border:20px solid transparent;border-bottom-color:#e63946'></div>".to_owned(),
            &[(20, 36, RED), (20, 24, RED), (20, 5, WHITE), (3, 20, WHITE), (36, 20, WHITE), (5, 30, WHITE), (34, 30, WHITE)]),
        ("triangle without a top", "<div style='width:0;height:0;border-left:20px solid transparent;border-right:20px solid transparent;border-bottom:40px solid #e63946'></div>".to_owned(),
            &[(20, 36, RED), (20, 8, RED), (3, 20, WHITE), (36, 20, WHITE), (1, 1, WHITE)]),
        ("a clear side first", boxed("border:6px solid #e63946;border-top-color:transparent"),
            &[(20, 2, WHITE), (3, 20, RED), (36, 20, RED), (20, 36, RED)]),
        ("two colors", boxed("border:6px solid #e63946;border-right-color:#00f"),
            &[(20, 2, RED), (3, 20, RED), (36, 20, BLUE), (20, 36, RED)]),
        ("nothing but clear sides", boxed("background:#00f;border:6px solid transparent"),
            &[(20, 2, BLUE), (3, 20, BLUE), (36, 20, BLUE), (20, 36, BLUE)]),
        ("one side with a width", boxed("border:0 solid transparent;border-bottom:6px solid #e63946"),
            &[(20, 2, WHITE), (0, 20, WHITE), (39, 20, WHITE), (0, 36, RED), (39, 36, RED)]),
        ("elliptical corners", boxed("border:6px solid transparent;border-bottom-color:#e63946;border-radius:20px/12px"),
            &[(20, 2, WHITE), (3, 20, WHITE), (36, 20, WHITE), (20, 36, RED)]),
        ("one color all around", boxed("border:6px solid #e63946"),
            &[(20, 2, RED), (3, 20, RED), (36, 20, RED), (20, 36, RED), (20, 20, WHITE)]),
        // The fill fades together with the border over it, and doesn't show through that.
        ("faded", boxed("opacity:.5;background:#00f;border:6px solid transparent;border-bottom-color:#e63946"),
            &[(20, 2, [127, 127, 255]), (3, 20, [127, 127, 255]), (20, 36, [242, 156, 162]), (20, 20, [127, 127, 255])]),
        ("cut off inside", format!("<div style='box-sizing:border-box;width:40px;height:40px;overflow:hidden;border:6px solid transparent;border-bottom-color:#e63946'>{kid}</div>"),
            &[(20, 2, WHITE), (3, 20, WHITE), (36, 20, WHITE), (20, 36, RED)]),
    ];
    let boxes: Vec<&str> = looks.iter().map(|(_, html, _)| html.as_str()).collect();
    let mut wrong = Vec::new();
    for zoom in [1.0, 0.4, 0.15, 0.05] {
        let Some((drawn, _)) = window_or_skip(frames_at(zoom, &boxes)) else { return };
        for ((name, _, points), pixels) in looks.iter().zip(&drawn) {
            for &(x, y, want) in *points {
                let p = &pixels[(y * 40 + x) * 4..][..3];
                if p.iter().zip(want).any(|(got, want)| got.abs_diff(want) > 8) {
                    wrong.push(format!("{name} at {zoom}: {p:?} instead of {want:?} at {x},{y}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn only_borders_with_seams_take_elements_of_their_own() {
    for zoom in [1.0, 0.4] {
        for (css, own) in [
            ("border:4px solid transparent", 0), ("border:4px solid #f00", 0), ("border-bottom:4px solid #f00", 0),
            ("border:0 solid transparent;border-bottom:4px solid #f00", 0), ("border:4px none transparent;border-top:4px solid #f00", 0),
            ("border:4px solid transparent;border-bottom-color:#f00", 1), ("border:4px solid #f00;border-top-color:#00f", 2),
        ] {
            let tile = format!("<div style='width:20px;height:20px;{css}'></div>");
            let frames = frames_at(zoom, &[tile.as_str(); 9]);
            // The overview leaves out a box that draws nothing.
            assert_eq!(frames[0].children.first().map_or(0, |tile| tile.children.len()), own, "{css} at {zoom}");
        }
    }
}

#[test]
fn a_layer_mixes_with_what_lies_behind_clear_boxes_around_it() {
    let layer = "<div style='position:absolute;inset:0;background:#fff;mix-blend-mode:difference'></div>";
    let behind = "<div style='position:absolute;left:0;top:0;width:20px;height:40px;background:#000'></div>";
    let tile = |wrapper: &str| format!("<div style='position:relative;width:40px;height:40px;background:#fff'>{behind}<div style='position:absolute;inset:0;{wrapper}'>{layer}</div></div>");
    let Some(at) = tiles_or_skip(&[&tile(""), &tile("background:rgba(0,0,0,.5)"), &tile("background:#fff")]) else { return };
    for (i, x, want) in [(0, 10, [255; 3]), (0, 30, [0; 3]), (1, 10, [255; 3]), (1, 30, [127; 3]), (2, 10, [0; 3]), (2, 30, [0; 3])] {
        assert!(near(&at(i, x, 20), want), "tile {i} at {x}: {:?}", at(i, x, 20));
    }
}

#[test]
fn inline_text_has_its_own_outline_fill_and_underline() {
    let text = |css: &str, span: &str| format!("<p style='margin:0;width:40px;height:40px;font:900 40px/40px Inter;{css}'><span style='{span}'>H</span></p>");
    let tiles = [
        text("", "color:transparent;-webkit-text-stroke:4px #00f"),
        text("color:#ff0;-webkit-text-stroke:4px #00f", "-webkit-text-stroke:0"),
        text("color:transparent;background:#f00;background-clip:text", "background:#00f;background-clip:text"),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let count = |tile: usize, color: [u8; 3]| (0..40).flat_map(|x| (0..40).map(move |y| (x, y))).filter(|&(x, y)| near(&at(tile, x, y), color)).count();
    assert!(count(0, [0, 0, 255]) > 60, "an outline of its own");
    assert_eq!(count(1, [0, 0, 255]), 0, "or none");
    assert!(count(1, [255, 255, 0]) > 40);
    assert!(count(2, [0, 0, 255]) > 40 && count(2, [255, 0, 0]) == 0, "its own background");
    let html = "<p style='margin:0;font:16px/20px Inter;text-decoration-style:wavy'>One <span style='text-decoration-line:underline;text-decoration-style:wavy'>two</span></p>";
    let doc = Document::empty("line", "Line", 0.);
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Line", plan.operations)).expect("insert").document;
    let (_, layout) = lay_out(&doc, &None, no_images());
    let run = layout.boxes.iter().find_map(|b| match &b.content { sheet_layout::Content::Text(run) => Some(run), _ => None }).expect("text");
    let lines = crate::text_host::decorations(run, 400.0, None);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0], rune::text::TextDecoration::underline(4..7).color(rune::Color::BLACK).wavy());
}

#[test]
fn vertical_text_is_hit_highlighted_and_limited_where_it_is_painted() {
    let lay = |css: &str| {
        let base = Document::empty("text", "Text", 0.);
        let html = format!("<p style='margin:0;font:16px/20px Inter;{css}'>one two three four five six</p>");
        let plan = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let doc = base.apply(&sheet_model::Transaction::new("Text", plan.operations)).expect("insert").document;
        let (_, layout) = lay_out(&doc, &None, no_images());
        layout.boxes.iter().find_map(|b| match &b.content { sheet_layout::Content::Text(run) => Some(([b.rect[2], b.rect[3]], run.as_ref().clone())), _ => None }).expect("text")
    };
    for (writing, first) in [("vertical-rl", [50.0, 0.0]), ("vertical-lr", [50.0, 0.0]), ("sideways-lr", [10.0, 100.0])] {
        let (size, run) = lay(&format!("width:60px;height:100px;writing-mode:{writing}"));
        let boxes = crate::text_host::review_text_boxes(&run, size, 0, 3);
        let [[x, y, w, h]] = boxes[..] else { panic!("{writing}: {boxes:?}") };
        assert!(h > w * 1.2, "{writing}: the word runs down the box: {boxes:?}");
        if writing != "vertical-lr" {
            assert!((x..x + w).contains(&first[0]) && (y - 1.0..=y + h + 1.0).contains(&first[1]), "{writing}: {boxes:?}");
        }
        // Between the middle of the word's two ends, whichever way it runs.
        let (top, bottom) = ([x + w / 2.0, y + 0.5], [x + w / 2.0, y + h - 0.5]);
        let hits = crate::text_host::review_text_hits(&run, size, top, bottom).expect("hits");
        assert_eq!(hits, if writing == "sideways-lr" { [3, 0] } else { [0, 3] }, "{writing}");
    }
    let free = lay("width:fit-content;height:100px;writing-mode:vertical-rl").0;
    let limited = lay("width:fit-content;height:100px;writing-mode:vertical-rl;overflow:hidden;line-clamp:1").0;
    assert!(free[0] >= 40.0, "{free:?}");
    assert_eq!(limited[0], 20.0);
}

#[test]
fn a_tile_counts_the_stops_its_gradient_has_at_its_real_length() {
    let css = "background-image:repeating-linear-gradient(45deg in oklab, red 0px, blue 10px)";
    let layers = layers_of(css, 1000.0, 1000.0);
    let end = layers.iter().map(|layer| match layer {
        crate::paint::Layer::Linear(_, stops, ..) => stops.last().map_or(0.0, |(at, _)| *at),
        other => panic!("not a linear layer: {other:?}"),
    }).fold(0.0, f32::max);
    // A ramp cut short ends before its line does.
    assert!(end > 0.99, "{end} after {} layers", layers.len());
}

/// Whatever the cache says by the time the frame is inspected, it reports what its still got.
#[test]
fn a_frame_records_the_pictures_its_shaders_sampled() {
    if sheet_shaders::gpu::cpu_only() { return; }
    let gpu = match sheet_shaders::gpu::offscreen_gpu() {
        Ok(gpu) => Arc::new(gpu),
        Err(e) if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() => return eprintln!("skipping: no GPU ({e})"),
        Err(e) => panic!("gpu: {e}"),
    };
    let mut sample = shader_doc("f");
    let Some(sheet_model::Node::Element(frame)) = sample.nodes.get_mut("f") else { panic!("frame") };
    frame.attributes.insert(sheet_shaders::NAME_ATTRIBUTE.into(), "water".into());
    frame.attributes.insert(sheet_shaders::PARAMS_ATTRIBUTE.into(), r#"{"image":"asset:missing"}"#.into());
    let page = capture::scene(Arc::new(sample), &opts(None, 1.0), true).expect("scene");
    let (_, reason) = capture::draw_with(Ok(gpu), page, 1.0, ImageFormat::Png, false, |_, painted| painted.sources.get("asset:missing").copied())
        .expect("a frame");
    assert!(matches!(reason, Some(Some(_))), "{reason:?}");
}

#[test]
fn a_line_limit_is_shared_by_all_the_lines_of_a_block() {
    use sheet_layout::Content;
    let lay = |css: &str, inner: &str| {
        let base = Document::empty("limit", "Limit", 0.);
        let html = format!("<div style='width:100px;font:16px/20px Inter;overflow:hidden;{css}'>{inner}</div>");
        let import = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let doc = base.apply(&sheet_model::Transaction::new("Limit", import.operations)).expect("insert").document;
        let (_, layout) = lay_out(&doc, &None, no_images());
        let texts = layout.boxes.iter().filter(|b| matches!(b.content, Content::Text(_))).count();
        (layout.boxes[layout.by_node[&import.roots[0]]].rect[3], texts, layout.by_node.len())
    };
    let plain = "unicode-bidi:plaintext;white-space:pre-line";
    let three = "one<br>two<br>three";
    assert_eq!(lay(plain, three).0, 60.0);
    assert_eq!(lay(&format!("{plain};line-clamp:1"), three), (20.0, 1, 1));
    // The second paragraph takes the lines the first leaves.
    assert_eq!(lay(&format!("{plain};line-clamp:3"), "one<br>two three four five six seven eight nine<br>ten").0, 60.0);
    // Three boxes, each on a line of its own, and a paragraph after them.
    let boxes = "<b style='display:inline-block;width:80px;height:20px;vertical-align:top'></b>".repeat(3);
    let free = lay("", &boxes);
    assert_eq!((free.0, free.2), (60.0, 4));
    let limited = lay("line-clamp:2", &boxes);
    assert_eq!((limited.0, limited.2), (40.0, 3));
}

#[test]
fn an_svg_picture_is_known_past_its_header() {
    let svg = |header: &str| format!("{header}<svg xmlns='http://www.w3.org/2000/svg' width='30' height='20'><rect width='30' height='20' fill='red'/></svg>");
    for header in ["".to_owned(), format!("<?xml version='1.0'?>\n<!--{}-->\n", "x > ".repeat(2000)), "<!DOCTYPE svg [<!ENTITY a 'b'>]>\n".to_owned()] {
        let file = svg(&header).into_bytes();
        let images = Images::new(Arc::new(move |_| Some(file.clone())), false);
        assert_eq!(images.get("asset:a").map(|(_, size)| size), Some((30.0, 20.0)), "{}", &header[..header.len().min(30)]);
    }
}

#[test]
fn the_viewer_asks_for_each_face_by_the_name_it_has() {
    use rune::text::fonts::{blob::FontBlob, collection::FontCollection};
    for face in crate::fonts::FACE_FILES {
        let data = crate::fonts::file(face.file).expect(face.file);
        let mut collection = FontCollection::new();
        let (family, _) = collection.register_fonts(FontBlob::from_static(data), None).into_iter().next().expect("a face");
        assert_eq!(collection.family_name(family).as_deref(), Some(face.family), "{}", face.file);
    }
}

#[test]
fn supplied_thumbnails_share_an_answer_and_settle_after_failure() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let log = calls.clone();
    let store = Images::supplied(move |_| { log.fetch_add(1, std::sync::atomic::Ordering::Relaxed); });
    assert!(store.thumb("asset:edge", 1).is_none());
    assert!(store.thumb("asset:edge", 64).is_none());
    assert!(store.get("asset:edge").is_none());
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
    let px = rune::Pixels::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 0]);
    store.supply("asset:edge", Some((px, (200., 100.))));
    assert_eq!(store.thumb("asset:edge", 1).expect("thumbnail").rgba(), [255, 0, 0, 128]);
    assert_eq!(store.thumb("asset:edge", 64).expect("small").size(), (2, 1));
    assert_eq!(store.get("asset:edge").expect("natural size").1, (200., 100.));
    assert!(store.thumb("asset:photo", 64).is_none());
    store.supply("asset:photo", None);
    assert!(!Images::awaiting(|| store.thumb("asset:photo", 64)).1);
    assert!(Images::failing(|| store.thumb("asset:photo", 64)).1);
    assert!(store.retry_failed());
    assert!(store.thumb("asset:photo", 64).is_none());
    store.supply("asset:photo", Some((rune::Pixels::from_rgba(256, 128, vec![255; 256 * 128 * 4]), (256., 128.))));
    assert_eq!(store.thumb("asset:photo", 64).expect("scaled").size(), (64, 32));
}

#[test]
fn a_later_supplied_thumbnail_reuses_the_best_ready_pixels() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let log = calls.clone();
    let store = Images::supplied(move |_| { log.fetch_add(1, std::sync::atomic::Ordering::Relaxed); });
    assert!(store.get("asset:photo").is_none());
    store.supply("asset:photo", Some((rune::Pixels::from_rgba(256, 128, vec![255; 256 * 128 * 4]), (400., 200.))));
    for side in [32, 64, 16] {
        assert_eq!(store.thumb("asset:photo", side).expect("cached thumbnail").size(), (side, side / 2));
    }
    assert_eq!(store.get("asset:photo").expect("original").1, (400., 200.));
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[test]
fn forgetting_an_asset_drops_every_source_that_names_it() {
    let images = Images::supplied(|_| {});
    let sources = ["/api/asset/one", "asset:one", "asset:one?v=1", "asset:one-more"];
    for src in sources {
        assert!(images.get(src).is_none());
        images.supply(src, Some((rune::Pixels::from_rgba(1, 1, vec![255; 4]), (40., 20.))));
    }
    images.forget_asset("one");
    assert_eq!(sources.map(|src| images.get(src).is_some()), [false, false, false, true]);
}

#[test]
fn a_supplied_store_asks_once_and_lays_out_with_the_size_it_is_given() {
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = asked.clone();
    let images = crate::Images::supplied(move |src| log.lock().expect("log").push(src.to_owned()));
    let (_, awaits) = crate::Images::awaiting(|| images.get("asset:0"));
    assert!(awaits && images.get("asset:0").is_none());
    assert_eq!(*asked.lock().expect("log"), ["asset:0"]);
    let before = images.generation();
    images.supply("asset:0", Some((rune::Pixels::from_rgba(1, 1, vec![255; 4]), (40., 20.))));
    assert_ne!(images.generation(), before);
    assert_eq!(images.get("asset:0").map(|(_, size)| size), Some((40., 20.)));
}

fn moni60_import(html: &str) -> Document {
    let doc = Document::empty("moni60", "MONI-60", 0.);
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    doc.apply(&sheet_model::Transaction::new("MONI-60", plan.operations)).expect("insert").document
}

/// `transform-origin: 0 0` must pivot about the top-left corner (CSS Transforms 1 §2.2), not the
/// center the `%`-only parser falls back to.
#[test]
fn moni60_transform_origin_zero_rotates_about_the_top_left() {
    let doc = moni60_import(
        "<div style='width:300px;height:300px;background:#fff'>\
         <div style='position:absolute;left:20px;top:20px;width:200px;height:80px;background:#000;transform-origin:0 0;transform:rotate(90deg)'></div></div>",
    );
    let root = doc.roots.first().cloned().expect("one root");
    let o = CaptureOptions { root: Some(&root), width: 300., pixel_ratio: 1.0, format: ImageFormat::Png, images: no_images() };
    let img = match capture(Arc::new(doc), &o) {
        Ok(c) => image::load_from_memory(&c.bytes).expect("png").to_rgba8(),
        Err(e) => panic!("capture: {e}"),
    };
    let ink = img.get_pixel(10, 100).0;
    assert!(ink[..3].iter().all(|c| *c < 60), "rotated about 0 0, ink covers x 0..20, y 20..220 (got {ink:?})");
    let empty = img.get_pixel(120, 100).0;
    assert!(empty[..3].iter().all(|c| *c > 200), "nothing paints at x 120 (got {empty:?})");
}

/// A box with an empty side still pivots about a pixel origin, for both ways of painting a transform.
#[test]
fn moni60_transform_origin_pixels_hold_on_an_empty_side() {
    for (size, origin, transform, inside, outside) in [
        ("width:0;height:40px", "10px 0", "scale(2)", (95, 110), (125, 110)),
        ("width:40px;height:0", "0 10px", "scale(2)", (110, 95), (110, 125)),
        ("width:0;height:40px", "10px 0", "scale(2,1)", (95, 110), (125, 110)),
    ] {
        let doc = moni60_import(&format!(
            "<div style='position:relative;width:300px;height:300px;background:#fff'>\
             <div style='position:absolute;left:100px;top:100px;{size};transform-origin:{origin};transform:{transform}'>\
             <div style='position:absolute;left:0;top:0;width:15px;height:15px;background:#000'></div></div></div>",
        ));
        let root = doc.roots[0].clone();
        let o = CaptureOptions { root: Some(&root), width: 300., pixel_ratio: 1.0, format: ImageFormat::Png, images: no_images() };
        let Some(cap) = capture_or_skip(doc, &o) else { return };
        let img = decode(&cap);
        let (ink, empty) = (img.get_pixel(inside.0, inside.1).0, img.get_pixel(outside.0, outside.1).0);
        assert!(ink[0] < 60, "{size} {transform}: ink starts 10px before the box (got {ink:?})");
        assert!(empty[0] > 200, "{size} {transform}: ink ends 20px after the box (got {empty:?})");
    }
}

/// MONI-60: the `background` shorthand resets every background longhand it omits, including
/// `background-size` to `auto` (CSS Backgrounds 3 §3.11), so an earlier `background-size`
/// does not keep tiling the shorthand's new image.
#[test]
fn moni60_background_shorthand_resets_background_size() {
    let doc = Document::empty("moni60", "MONI-60", 0.);
    let html = "<style>.size{background-size:50px 50px}.bg{background:linear-gradient(90deg,#f00 50%,#00f 50%)}</style>\
        <div style='width:300px;height:120px;background:#fff'>\
        <div class='size bg' style='width:200px;height:100px'></div></div>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("MONI-60", plan.operations)).expect("insert").document;
    let root = doc.roots[0].clone();
    let o = CaptureOptions { root: Some(&root), width: 300.0, pixel_ratio: 1.0, format: ImageFormat::Png, images: no_images() };
    let Some(cap) = capture_or_skip(doc, &o) else { return };
    let img = decode(&cap);
    let left = img.get_pixel(80, 50).0;
    assert!(left[0] > 200 && left[1] < 60 && left[2] < 60, "x=80 is red at auto size (got {left:?})");
    let right = img.get_pixel(120, 50).0;
    assert!(right[2] > 200 && right[0] < 60, "x=120 is blue at auto size (got {right:?})");
}

fn svg_of(html: &str) -> String {
    let doc = Document::empty("svg", "Svg", 0.);
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("svg", plan.operations)).expect("insert").document;
    crate::vector::svg(Arc::new(doc), &opts(None, 1.0)).expect("svg").svg
}

#[test]
fn svg_exports_keep_each_pictures_ids_apart() {
    let icon = |ink: &str| format!(r##"<svg width="20" height="20"><defs><linearGradient id="grad1"><stop stop-color="{ink}"/></linearGradient></defs><rect width="20" height="20" fill="url(#grad1)"/><path d="M0 0H9" style="stroke:url('#grad1')"/></svg>"##);
    let svg = svg_of(&format!(
        r##"<div style="width:90px;height:40px;background:linear-gradient(red,blue)">{}{}<svg width="9" height="9"><rect width="9" height="9" fill="url(#grad1)"/></svg></div>"##,
        icon("blue"), icon("lime"),
    ));
    let parsed = roxmltree::Document::parse(&svg).expect("XML");
    let all: Vec<_> = parsed.descendants().filter(|n| n.is_element()).collect();
    let ids: Vec<&str> = all.iter().filter_map(|n| n.attribute("id")).collect();
    assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), ids.len(), "{svg}");
    assert_eq!(all.iter().filter(|n| n.has_tag_name("linearGradient")).count(), 3, "the page's own and one for each icon: {svg}");
    // What a paint points at in the file, as the color it starts with.
    let ink = |paint: &str| paint.strip_prefix("url(#").and_then(|rest| rest.strip_suffix(')')).map(|id| {
        let server = all.iter().find(|n| n.attribute("id") == Some(id)).unwrap_or_else(|| panic!("{id} points at nothing: {svg}"));
        server.first_element_child().and_then(|stop| stop.attribute("stop-color")).expect("a color").to_owned()
    });
    let inner: Vec<_> = all.iter().filter(|n| n.has_tag_name("svg") && n.parent_element().is_some()).collect();
    assert_eq!(inner.len(), 3, "{svg}");
    for (icon, own) in inner.iter().zip([Some("#0000ff"), Some("#00ff00"), None]) {
        let paint = |tag: &str, name: &str| icon.children().find(|n| n.has_tag_name(tag)).map(|n| n.attribute(name).expect("a paint"));
        let filled = paint("rect", "fill").expect("a rectangle");
        assert_eq!(ink(filled).as_deref(), own, "{svg}");
        match own {
            Some(_) => assert_eq!(ink(paint("path", "stroke").expect("a path")).as_deref(), own, "{svg}"),
            None => assert_eq!(filled, "none", "another picture's gradient stays out of reach: {svg}"),
        }
    }
}

#[test]
fn svg_exports_keep_inherited_color_and_stylesheet_visibility() {
    let svg = svg_of(r##"<style>.gone{display:none}.off{visibility:hidden}.ink{fill:#00ff00}.half{opacity:.5}</style>
        <div style="width:90px;height:40px;color:#ff0000"><svg class="half" width="20" height="20">
        <rect width="5" height="5" fill="currentColor"/><circle class="gone" r="5"/><ellipse class="off" rx="5" ry="5"/><path class="ink" d="M0 0H9V9"/></svg></div>"##);
    let parsed = roxmltree::Document::parse(&svg).expect("XML");
    let icon = parsed.descendants().find(|n| n.has_tag_name("svg") && n.parent_element().is_some()).expect("the inline SVG");
    assert_eq!(icon.attribute("overflow"), Some("visible"), "{svg}");
    let said = |tag: &str, name: &str| icon.descendants().find(|n| n.has_tag_name(tag)).unwrap_or_else(|| panic!("no {tag}: {svg}")).attribute(name);
    // Programs that don't know `currentColor` or stylesheets read what those come to.
    assert_eq!(said("rect", "fill"), Some("#ff0000"), "{svg}");
    assert_eq!(said("path", "fill"), Some("#00ff00"), "{svg}");
    assert_eq!(said("ellipse", "visibility"), Some("hidden"), "{svg}");
    assert!(!svg.contains("currentColor") && !svg.contains("class=") && !svg.contains("<circle"), "{svg}");
    assert_eq!(svg.matches("opacity=").count(), 1, "the root's opacity applies once: {svg}");
}

#[test]
fn corners_shrink_together_and_follow_borders_and_shadows() {
    use crate::css_geom::*;
    let near = |a: Radii, b: Radii| a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-3);
    // The side that is shortest for its corners sets the factor for all of them, even square to it.
    let s = background_style("border-radius:40px 40px 10px 10px");
    assert!(near(corners_elliptical(&s, 40., 40.), [[20.; 2], [20.; 2], [5.; 2], [5.; 2]]));
    assert_eq!(corners(&s, 200., 200.), [40., 40., 10., 10.]);
    // Percentages are of the width across and of the height down.
    let oval = corners_elliptical(&background_style("border-radius:50% / 25%"), 200., 80.);
    assert!(near(oval, [[100., 20.]; 4]), "{oval:?}");
    assert_eq!(corners(&background_style("border-radius:30px 0 / 10px 20px"), 200., 200.), [10., 0., 10., 0.]);
    assert!(near(corners_elliptical(&background_style("border-radius:9px"), 0., 0.), [[0.; 2]; 4]));
    // Whatever the radii, neighbors fit on their side and keep their proportions.
    for i in 0..400u32 {
        let v = |k: u32| ((i * 37 + k * 91) % 97) as f32;
        let (w, h) = (1. + v(1), 1. + v(2) * 2.);
        let given: Radii = std::array::from_fn(|c| [1. + v(3 + c as u32), 1. + v(13 + c as u32)]);
        let [tl, tr, br, bl] = fit_radii(given, w, h);
        for (side, sum) in [(w, tl[0] + tr[0]), (h, tr[1] + br[1]), (w, br[0] + bl[0]), (h, bl[1] + tl[1])] {
            assert!(sum <= side * 1.0001, "{given:?} in {w}×{h}: {sum}");
        }
        let factor = tl[0] / given[0][0];
        assert!(factor <= 1. && near([tl, tr, br, bl], given.map(|r| r.map(|v| v * factor))), "{given:?} in {w}×{h}");
    }

    assert_eq!(inner_radii([[20., 10.], [20., 10.], [4., 4.], [0., 0.]], [2., 4., 6., 8.]), [[12., 8.], [16., 8.], [0., 0.], [0., 0.]]);
    // Spread adds itself to a round corner and less to an almost square one.
    let spread = shadow_spread_radii([[0.; 2], [5., 10.], [10., 20.], [40.; 2]], 10.);
    assert!(near(spread, [[0.; 2], [13.75, 20.], [20., 30.], [50.; 2]]), "{spread:?}");
    assert_eq!(shadow_spread_radii([[4., 12.]; 4], -6.), [[0., 6.]; 4]);
    let mut last = 0.;
    for r in 1..60 {
        let grown = shadow_spread_radii([[r as f32 / 3.; 2]; 4], 10.)[0][0];
        assert!(grown > last && grown <= r as f32 / 3. + 10. + 1e-3, "{r}: {grown}");
        last = grown;
    }

    let s = background_style("border:2px solid red;border-left-width:6px;padding:3px 10%");
    assert_eq!(padding_box([10., 20., 100., 50.], &s), [16., 22., 92., 46.]);
    // Layout resolves the percentages, which are of a box around this one.
    assert_eq!(area_box(sheet_css::paint::BoxArea::Content, [0., 0., 100., 50.], &s, [3., 40., 3., 40.]), [46., 5., 12., 40.]);
    assert_eq!(area_insets(sheet_css::paint::BoxArea::Padding, &s, [3.; 4]), [2., 2., 2., 6.]);
    assert_eq!(inline_padding(&s, 400.), [3., 40., 3., 40.]);
    // Until the block around it has a width, the points beside a percentage count alone.
    let inline = background_style("padding:0 calc(4px + 10%) 0 max(6px, 10%)");
    assert_eq!([0., 200.].map(|width| inline_padding(&inline, width)), [[0., 4., 0., 6.], [0., 24., 0., 20.]]);
    assert_eq!(rounded_rect_path([1., 2., 10., 20.], [[0.; 2]; 4]), "M1 2h10v20h-10Z");
    assert_eq!(rounded_rect_path([0., 0., 10., 20.], [[2., 3.], [0.; 2], [0.; 2], [0.; 2]]), "M2 0H10A0 0 0 0 1 10 0V20A0 0 0 0 1 10 20H0A0 0 0 0 1 0 20V3A2 3 0 0 1 2 0Z");
}

#[test]
fn pictures_fit_and_shadows_blur_as_css_says() {
    use crate::css_geom::*;
    use sheet_css::style::ObjectFit as Fit;
    let middle = &[sheet_css::Length::pct(50.), sheet_css::Length::pct(50.)];
    let corner = &[sheet_css::Length::px(3.), sheet_css::Length::pct(100.)];
    for (fit, natural, pos, want) in [
        (Fit::Fill, (10., 10.), middle, [0., 0., 100., 40.]), (Fit::Contain, (20., 20.), middle, [30., 0., 40., 40.]), (Fit::Cover, (20., 20.), middle, [0., -30., 100., 100.]),
        (Fit::None, (20., 20.), middle, [40., 10., 20., 20.]), (Fit::ScaleDown, (20., 20.), middle, [40., 10., 20., 20.]), (Fit::ScaleDown, (80., 80.), middle, [30., 0., 40., 40.]),
        (Fit::Contain, (20., 20.), corner, [3., 0., 40., 40.]), (Fit::Cover, (20., 20.), corner, [3., -60., 100., 100.]),
    ] {
        assert_eq!(object_fit_rect(fit, pos, natural, 100., 40.), want, "{fit:?} {natural:?}");
    }
    assert_eq!((box_shadow_sigma(8.), text_shadow_sigma(8.), filter_blur_sigma(8.), drop_shadow_sigma(8.)), (4., 4., 8., 8.));
}

#[test]
fn dashes_fit_their_side_as_chrome_draws_them() {
    use crate::css_geom::chrome_dash_pattern;
    use sheet_css::style::BorderStyle::{Dashed, Dotted, Solid};
    // Measured in Chrome.
    for (length, width, style, want) in [
        (50., 3., Dashed, Some((6., 2.8, 6))), (33., 8., Dashed, Some((13.2, 6.6, 2))), (20., 5., Dashed, None), (50., 4., Dotted, Some((4., 3.6667, 7))),
        (50., 3., Solid, None), (0., 3., Dashed, None),
    ] {
        let got = chrome_dash_pattern(length, width, style);
        let same = match (got, want) {
            (Some(a), Some(b)) => (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3 && a.2 == b.2,
            (a, b) => a.is_none() && b.is_none(),
        };
        assert!(same, "{style:?} {width} on {length}: {got:?}");
    }
    // A pattern starts and ends on a dash.
    for (length, width, style) in (1..60).flat_map(|l| (1..9).flat_map(move |w| [Dashed, Dotted].map(|s| (l as f32 * 7.3, w as f32, s)))) {
        let Some((dash, gap, count)) = chrome_dash_pattern(length, width, style) else { continue };
        assert!(dash > 0. && gap >= 0. && count > 0, "{style:?} {width} on {length}");
        let drawn = count as f32 * dash + (count - 1) as f32 * gap;
        assert!(count == 1 || (drawn - length).abs() < 1e-2, "{style:?} {width} on {length}: {drawn}");
    }
}

#[test]
fn gradient_stops_hide_what_a_renderer_mixes_differently() {
    use crate::css_geom::{gradient_stops_exact, linear_gradient_angle, linear_gradient_line};
    use sheet_css::Rgba;
    use sheet_css::paint::{Image, Stops};
    let gradient = |stops: &str| match background_style(&format!("background-image:linear-gradient({stops})")).background_images() {
        [Image::Linear { direction, stops, .. }] => (*direction, stops.clone()),
        other => panic!("{stops}: {other:?}"),
    };
    // `to top right` runs through the other two corners halfway, whatever the box.
    let (to_corner, _) = gradient("to top right, red, blue");
    for (w, h) in [(200f32, 100f32), (30., 170.), (64., 64.)] {
        let (dx, dy, line) = linear_gradient_line(to_corner, w, h);
        assert!((dx - h / w.hypot(h)).abs() < 1e-6 && (dy + w / w.hypot(h)).abs() < 1e-6, "{w}×{h}");
        for (x, y, want) in [(0., 0., 0.5), (w, h, 0.5), (w, 0., 1.), (0., h, 0.)] {
            let at = ((x - w / 2.) * dx + (y - h / 2.) * dy) / line + 0.5;
            assert!((at - want).abs() < 1e-5, "{w}×{h} at {x},{y}: {at}");
        }
        let angle = linear_gradient_angle(to_corner, w, h);
        assert!((angle.sin() - dx).abs() < 1e-6 && (-angle.cos() - dy).abs() < 1e-6);
    }
    let (right, _) = gradient("to right, red, blue");
    assert_eq!(linear_gradient_line(right, 200., 100.), (1., 0., 200.));

    // What CSS shows: channels weighed by their opacity.
    let shown = |c: Rgba| [c.r * c.a, c.g * c.a, c.b * c.a, c.a];
    let mixed = |a: Rgba, b: Rgba, t: f32| {
        let mix = |x: f32, y: f32| x + (y - x) * t;
        Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: mix(a.a, b.a) }
    };
    let worst = |ramp: &[(f32, Rgba)], stops: &Stops, straight: bool| {
        (0..=2000).map(|i| i as f32 / 2000.).map(|x| {
            let k = ramp.windows(2).position(|p| p[0].0 <= x && x <= p[1].0 && p[1].0 > p[0].0).expect("covered");
            let ((from, a), (to, b)) = (ramp[k], ramp[k + 1]);
            let t = (x - from) / (to - from);
            let drawn = if straight { mixed(a, b, t) } else { a.mix(b, t, false) };
            let want = stops.space.mix(stops.list[0].color.resolve(Rgba::BLACK), stops.list[1].color.resolve(Rgba::BLACK), x);
            shown(drawn).into_iter().zip(shown(want)).fold(0f32, |most, (x, y)| most.max((x - y).abs()))
        }).fold(0f32, f32::max)
    };
    let half_step = 0.5 / 255. + 2e-5;
    for from in ["#ffffffff", "#000000ff", "#ff000080", "#00ff0001", "#0000ff02", "#12345600"] {
        for to in ["#000000ff", "#ffffff01", "#00ffff40", "#ffffff00", "#fefefeff"] {
            let (_, stops) = gradient(&format!("{from}, {to}"));
            let ramp = gradient_stops_exact(&stops, Rgba::BLACK, 100., true, None);
            assert!(ramp.len() <= 24, "{from} to {to}: {} pieces", ramp.len() - 1);
            let off = worst(&ramp, &stops, true);
            assert!(off <= half_step, "{from} to {to}: off by {} steps", off * 255.);
            assert_eq!(gradient_stops_exact(&stops, Rgba::BLACK, 100., false, None).len(), 2, "nothing to add for {from} to {to}");
        }
    }
    // A clear end takes the color it fades into, to the bit, and needs no more stops.
    let (_, fade) = gradient("#3366cc, transparent");
    let ramp = gradient_stops_exact(&fade, Rgba::BLACK, 100., true, None);
    assert_eq!(ramp.len(), 2);
    assert_eq!((ramp[1].1.r, ramp[1].1.g, ramp[1].1.b, ramp[1].1.a), (ramp[0].1.r, ramp[0].1.g, ramp[0].1.b, 0.));
    // Between two colors it is one stop of each.
    let (_, dip) = gradient("red, transparent, blue");
    let ramp = gradient_stops_exact(&dip, Rgba::BLACK, 100., true, None);
    assert_eq!(ramp.iter().map(|(at, c)| (*at, c.r, c.b, c.a)).collect::<Vec<_>>(), [(0., 1., 0., 1.), (0.5, 1., 0., 0.), (0.5, 0., 1., 0.), (1., 0., 1., 1.)]);

    // Colors mixed in another space bend, and get as many stops as they are allowed.
    for space in ["in oklch", "in oklab", "in hsl longer hue"] {
        let (_, stops) = gradient(&format!("{space}, #f00, #00ff0080"));
        for straight in [false, true] {
            let off = worst(&gradient_stops_exact(&stops, Rgba::BLACK, 100., straight, None), &stops, straight);
            assert!(off <= 1.5 / 255., "{space}: off by {} steps", off * 255.);
        }
        assert!(gradient_stops_exact(&stops, Rgba::BLACK, 100., false, Some(16)).len() <= 16);
    }
}

#[test]
fn stops_past_the_line_are_cut_or_stretch_it() {
    use crate::css_geom::{cut_stops, line_around_stops, stops_within_line};
    use sheet_css::Rgba;
    let gray = |v: f32| Rgba { r: v, g: v, b: v, a: 1. };
    let seen = |ramp: &[(f32, Rgba)]| ramp.iter().map(|(at, c)| ((at * 100.).round() as i32, (c.r * 100.).round() as i32)).collect::<Vec<_>>();
    let ramp = vec![(-0.5, gray(0.)), (1.5, gray(1.))];
    assert_eq!(seen(&stops_within_line(ramp.clone())), [(0, 25), (100, 75)]);
    let (lo, hi, along) = line_around_stops(&ramp);
    assert_eq!((lo, hi, seen(&along)), (-0.5, 1.5, vec![(0, 0), (100, 100)]));
    // Inside the line there is nothing to do.
    let inside = vec![(0.2, gray(0.)), (0.8, gray(1.))];
    assert_eq!(seen(&stops_within_line(inside.clone())), [(20, 0), (80, 100)]);
    let (lo, hi, along) = line_around_stops(&inside);
    assert_eq!((lo, hi, seen(&along)), (0., 1., vec![(20, 0), (80, 100)]));
    // Rune's limit counts the stops in sight, not the ones before them.
    let early: String = (0..18).map(|i| format!("#f00 {}%, ", (i - 18) * 5)).collect();
    let style = background_style(&format!("background-image:linear-gradient({early}#0f0 50%, #00f 100%)"));
    let [sheet_css::paint::Image::Linear { stops, .. }] = style.background_images() else { panic!("one gradient") };
    let ramp = crate::paint::gradient_stops(stops, Rgba::BLACK, 100.);
    assert_eq!(ramp.last().map(|(at, c)| (*at, c.r, c.b)), Some((1., 0., 1.)));
    // All on one side leaves the nearest color, and a hard stop on the edge the color on its inside.
    assert_eq!(seen(&stops_within_line(vec![(1.2, gray(0.3)), (1.4, gray(1.))])), [(100, 30)]);
    assert_eq!(seen(&cut_stops(&[(0., gray(0.)), (0.5, gray(0.)), (0.5, gray(1.)), (1., gray(1.))], 0.5, 1.)), [(50, 100), (100, 100)]);
}

const HALVES: &str = "data:image/svg+xml,%3Csvg xmlns=%27http://www.w3.org/2000/svg%27 width=%2740%27 height=%2720%27%3E%3Crect width=%2720%27 height=%2720%27 fill=%27%23f00%27/%3E%3Crect x=%2720%27 width=%2720%27 height=%2720%27 fill=%27%2300f%27/%3E%3C/svg%3E";

#[test]
fn borders_draw_over_every_kind_of_background() {
    let boxed = |css: &str, inside: &str| format!("<div style='width:40px;height:40px;box-sizing:border-box;border:6px solid #0f0;{css}'>{inside}</div>");
    let kid = "<div style='width:60px;height:60px;margin:-10px;background:#00f'></div>";
    let tiles = [
        boxed("background:linear-gradient(#f00,#f00)", ""),
        boxed(&format!("background-image:url(&quot;{HALVES}&quot;);background-size:100% 100%"), ""),
        boxed("background:radial-gradient(#f00,#f00);border-radius:8px", ""),
        boxed("background:#f00", ""),
        // Halfway see-through, over the gradient that goes on below it.
        boxed("background:linear-gradient(#f00,#f00);border-color:#0000ff80", ""),
        boxed("background:linear-gradient(#f00,#f00);border-right-color:#ff0", ""),
        boxed("background:linear-gradient(#f00,#f00);overflow:hidden", kid),
        boxed("background:linear-gradient(#f00,#f00);border-right-color:#ff0;overflow:hidden", kid),
        format!("<img src=\"{HALVES}\" style='width:40px;height:40px;box-sizing:border-box;border:6px solid #0f0;padding:4px;background:#ff0;object-fit:fill'>"),
        // Dashes from corner to corner, with the background between them.
        boxed("background:#f00;border-style:dashed", ""),
        // See-through dashes are no darker where two sides cross.
        boxed("border:6px dashed #0000ff80", ""),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let (red, green, blue, yellow) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]);
    for (tile, x, y, want) in [
        (0, 3, 20, green), (0, 20, 37, green), (0, 20, 20, red), (1, 20, 2, green), (1, 3, 20, green), (1, 10, 20, red), (1, 30, 20, blue),
        (2, 3, 20, green), (2, 20, 3, green), (2, 20, 20, red), (3, 3, 20, green), (3, 20, 20, red),
        (4, 3, 20, [127, 0, 128]), (4, 20, 20, red), (5, 3, 20, green), (5, 37, 20, yellow), (5, 20, 20, red),
        (6, 3, 20, green), (6, 37, 20, green), (6, 20, 3, green), (6, 20, 20, blue), (7, 3, 20, green), (7, 37, 20, yellow), (7, 20, 20, blue),
        (8, 3, 20, green), (8, 8, 20, yellow), (8, 12, 20, red), (8, 28, 20, blue),
        (9, 3, 3, green), (9, 10, 3, green), (9, 13, 3, red), (9, 37, 37, green), (9, 20, 20, red),
        (10, 3, 3, [127, 127, 255]), (10, 10, 3, [127, 127, 255]), (10, 37, 37, [127, 127, 255]), (10, 20, 20, [255; 3]),
    ] {
        assert!(near(&at(tile, x, y), want), "tile {tile} at {x},{y}: {:?}", at(tile, x, y));
    }
}

#[test]
fn backgrounds_and_pictures_start_where_css_puts_them() {
    let picture = |css: &str| format!("<img src=\"{HALVES}\" style='display:block;width:40px;height:40px;{css}'>");
    let tiles = [
        // The first color ends at the inner edge of the border, not below it.
        "<div style='width:40px;height:40px;box-sizing:border-box;border-left:20px solid transparent;background:linear-gradient(90deg,#f00 50%,#00f 50%) no-repeat'></div>".to_owned(),
        "<div style='width:40px;height:40px;box-sizing:border-box;border-left:20px solid transparent;background:linear-gradient(90deg,#f00 50%,#00f 50%) border-box'></div>".to_owned(),
        // The color ends where the lowest layer does.
        "<div style='width:40px;height:40px;box-sizing:border-box;padding:10px;background:linear-gradient(#f00,#f00) content-box #00f'></div>".to_owned(),
        // Halfway along `to top right` lies on the other two corners.
        "<div style='width:40px;height:10px;background:linear-gradient(to top right,#f00 50%,#00f 50%)'></div>".to_owned(),
        picture("object-fit:none;object-position:right bottom"),
        picture("object-fit:contain;object-position:left top"),
        picture("object-fit:cover;object-position:100% 0"),
        picture("object-fit:cover"),
        picture("object-fit:none;object-position:-10px 5px"),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let (red, blue, white) = ([255, 0, 0], [0, 0, 255], [255; 3]);
    for (tile, x, y, want) in [
        (0, 10, 20, white), (0, 25, 20, red), (0, 35, 20, blue), (1, 10, 20, red), (1, 25, 20, blue), (2, 5, 20, white), (2, 20, 20, red), (2, 20, 35, white),
        // The line between the colors falls from the top left to the bottom right corner.
        (3, 10, 1, blue), (3, 10, 5, red), (3, 30, 5, blue), (3, 30, 9, red),
        (4, 10, 10, white), (4, 10, 30, red), (4, 30, 30, blue), (5, 10, 10, red), (5, 30, 10, blue), (5, 10, 30, white),
        (6, 5, 20, blue), (6, 35, 20, blue), (7, 10, 20, red), (7, 30, 20, blue), (8, 5, 10, red), (8, 15, 10, blue), (8, 35, 10, white), (8, 5, 2, white), (8, 5, 30, white),
    ] {
        assert!(near(&at(tile, x, y), want), "tile {tile} at {x},{y}: {:?}", at(tile, x, y));
    }
}

#[test]
fn corners_too_large_for_their_box_shrink_together() {
    let Some(at) = tiles_or_skip(&[
        "<div style='width:40px;height:40px;background:#f00;border-radius:40px 40px 10px 10px'></div>",
        "<div style='width:40px;height:40px;background:#f00;border-radius:20px 20px 5px 5px'></div>",
        "<div style='width:40px;height:40px;background:#f00;border-radius:20px 20px 10px 10px'></div>",
    ]) else { return };
    let same = |a: usize, b: usize| (0..40).flat_map(|y| (0..40).map(move |x| (x, y))).all(|(x, y)| at(a, x, y) == at(b, x, y));
    assert!(same(0, 1), "the bottom corners halve with the top ones");
    assert!(!same(0, 2), "the bottom corners keep a size that fits by itself");
}

#[test]
fn shadows_blur_by_half_their_length_and_filters_by_all_of_it() {
    let cut = |css: &str, inside: &str| format!("<div style='width:40px;height:40px;position:relative;overflow:hidden'><div style='position:absolute;left:-40px;width:120px;{css}'>{inside}</div></div>");
    let letters = "position:absolute;left:52px;top:0;margin:0;font:700 18px/18px Inter";
    let tiles = [
        cut("top:-60px;height:80px;box-shadow:0 0 10px #f0f", ""),
        cut("top:-60px;height:80px;background:#f0f;filter:blur(5px)", ""),
        cut("top:-160px;height:80px;background:#f0f;filter:drop-shadow(0 100px 5px #f0f)", ""),
        cut("top:0;height:40px", &format!("<p style='{letters};color:#f0f;text-shadow:0 20px 6px #f0f'>H</p>")),
        cut("top:0;height:40px", &format!("<p style='{letters};color:#f0f;filter:drop-shadow(0 20px 3px #f0f)'>H</p>")),
        cut("top:0;height:40px", &format!("<p style='{letters};color:#f0f;filter:drop-shadow(0 20px 6px #f0f)'>H</p>")),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let dark = |tile: usize, x: u32, y: u32| 1. - f32::from(at(tile, x, y)[1]) / 255.;
    for tile in 0..3 {
        // One standard deviation past the lower edge of a wide block, 16% of its shadow is left.
        let left = 0.1587;
        let y = (20..39).find(|&y| dark(tile, 20, y) <= left).expect("it fades");
        let (above, below) = (dark(tile, 20, y - 1), dark(tile, 20, y));
        let sigma = y as f32 - 0.5 + (above - left) / (above - below) - 20.;
        assert!((sigma - 5.).abs() < 0.5, "tile {tile}: {sigma}");
    }
    // Letters cast the same shadow either way, once their blurs name the same deviation.
    let apart = |a: usize, b: usize| (0..40).flat_map(|y| (0..40).map(move |x| (x, y))).map(|(x, y)| (dark(a, x, y) - dark(b, x, y)).abs()).fold(0f32, f32::max);
    assert!((0..40).any(|x| dark(3, x, 29) > 0.2), "the shadow is there");
    assert!(apart(3, 4) < 0.05, "{}", apart(3, 4));
    assert!(apart(3, 5) > 0.1, "{}", apart(3, 5));
}

#[test]
fn filters_draw_in_order_and_shadows_fall_from_any_box() {
    let Some(at) = tiles_or_skip(&[
        "<div style='position:absolute;left:4px;top:4px;width:16px;height:16px;background:#f00;filter:drop-shadow(16px 16px 0 #00f)'></div>",
        // The color steps reach only the shadows cast before them.
        "<div style='position:absolute;left:4px;top:4px;width:16px;height:16px;background:#f00;filter:drop-shadow(16px 16px 0 #00f) invert(1)'></div>",
        "<div style='position:absolute;left:4px;top:4px;width:16px;height:16px;background:#f00;filter:invert(1) drop-shadow(16px 16px 0 #00f)'></div>",
        // A second shadow falls from the first one too.
        "<div style='position:absolute;left:2px;top:2px;width:10px;height:10px;background:#f00;filter:drop-shadow(12px 0 0 #00f) drop-shadow(0 12px 0 #0f0)'></div>",
        // A box with nothing in it casts nothing; its child does.
        "<div style='position:absolute;inset:0;filter:drop-shadow(16px 16px 0 #00f)'><div style='width:16px;height:16px;background:#f00'></div></div>",
        "<div style='position:absolute;left:4px;top:4px;width:16px;height:16px;background:#f00;filter:brightness(.5) drop-shadow(16px 16px 0 #00f)'></div>",
        "<div style='position:absolute;left:4px;top:4px;width:16px;height:16px;background:#f00;filter:drop-shadow(16px 16px 0 #00f) brightness(.5)'></div>",
        // Brightness darkens every shadow cast before it, and none cast after.
        "<div style='position:absolute;left:2px;top:2px;width:10px;height:10px;background:#f00;filter:drop-shadow(12px 0 #00f) drop-shadow(0 12px #0f0) brightness(.5)'></div>",
        "<div style='position:absolute;left:2px;top:2px;width:10px;height:10px;background:#f00;filter:drop-shadow(12px 0 #00f) brightness(.5) drop-shadow(0 12px #0f0)'></div>",
    ]) else { return };
    let (red, green, blue, white) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [255; 3]);
    let (cyan, yellow) = ([0, 255, 255], [255, 255, 0]);
    for (tile, x, y, want) in [
        (0, 10, 10, red), (0, 30, 30, blue), (0, 30, 10, white), (1, 10, 10, cyan), (1, 30, 30, yellow), (2, 10, 10, cyan), (2, 30, 30, blue),
        (3, 6, 6, red), (3, 18, 6, blue), (3, 6, 18, green), (3, 18, 18, green), (3, 30, 6, white), (4, 8, 8, red), (4, 24, 24, blue), (4, 36, 36, white),
        (5, 10, 10, [128, 0, 0]), (5, 30, 30, blue), (6, 10, 10, [128, 0, 0]), (6, 30, 30, [0, 0, 128]),
        (7, 6, 6, [128, 0, 0]), (7, 18, 6, [0, 0, 128]), (7, 6, 18, [0, 128, 0]), (7, 18, 18, [0, 128, 0]), (7, 30, 6, white),
        (8, 6, 6, [128, 0, 0]), (8, 18, 6, [0, 0, 128]), (8, 6, 18, green), (8, 18, 18, green),
    ] {
        assert!(near(&at(tile, x, y), want), "tile {tile} at {x},{y}: {:?}", at(tile, x, y));
    }
}

#[test]
fn percentages_of_padding_move_pictures_and_backgrounds() {
    let boxed = |css: &str| format!("<div style='width:20px;height:20px;padding:25%;{css}'></div>");
    let tiles = [
        format!("<img src=\"{HALVES}\" style='display:block;width:40px;height:40px;box-sizing:border-box;padding:25%;object-fit:fill'>"),
        format!("<img src=\"{HALVES}\" style='display:block;width:40px;height:40px;box-sizing:border-box;padding:0 0 0 50%;object-fit:none;object-position:right top'>"),
        boxed("background:linear-gradient(#f00,#f00) content-box #00f"),
        boxed("background:linear-gradient(90deg,#f00 50%,#00f 50%) no-repeat;background-origin:content-box"),
        boxed(&format!("background:url(&quot;{HALVES}&quot;) no-repeat;background-size:100% 100%;background-origin:content-box")),
        boxed("background-color:#0f0;background-image:linear-gradient(#ff0,#ff0);background-blend-mode:multiply;background-clip:content-box"),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let (red, green, blue, white) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [255; 3]);
    for (tile, x, y, want) in [
        (0, 5, 20, white), (0, 35, 20, white), (0, 20, 5, white), (0, 15, 20, red), (0, 25, 20, blue),
        // The right half of the picture is all that fits.
        (1, 15, 10, white), (1, 22, 10, blue), (1, 37, 10, blue), (1, 30, 30, white),
        (2, 5, 20, white), (2, 20, 5, white), (2, 12, 12, red), (2, 27, 27, red), (2, 35, 20, white),
        (3, 5, 20, white), (3, 15, 20, red), (3, 25, 20, blue), (3, 35, 20, white),
        (4, 5, 20, white), (4, 15, 20, red), (4, 25, 20, blue), (4, 35, 20, white),
        (5, 5, 20, white), (5, 20, 20, green), (5, 20, 35, white),
    ] {
        assert!(near(&at(tile, x, y), want), "tile {tile} at {x},{y}: {:?}", at(tile, x, y));
    }
}

#[test]
fn a_shadow_spreads_almost_square_corners_by_less() {
    let boxed = |css: &str| format!("<div style='position:absolute;left:10px;top:10px;width:20px;height:20px;border-radius:2px;{css}'></div>");
    let tiles = [
        boxed("background:#00f;box-shadow:0 0 0 10px #f00"),
        // Nothing shows through a box without a fill, or through one that is half clear.
        boxed("box-shadow:0 0 0 10px #f00"),
        boxed("background:rgba(0,0,255,.5);box-shadow:0 0 0 10px #f00"),
        boxed("box-shadow:4px 0 0 6px #f00"),
        boxed("background:#00f;opacity:.5;box-shadow:0 0 0 10px #f00"),
        boxed("background:#00f;box-shadow:0 0 1px 9px #f00"),
        // The first of two lies on top.
        boxed("background:#00f;box-shadow:0 0 0 5px #0f0, 0 0 0 10px #f00"),
        boxed("background:#00f;border:3px solid #0f0;box-sizing:border-box;box-shadow:0 0 0 10px #f00"),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let (red, green, blue, white) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [255; 3]);
    // The corner is 2 + 10 × (1 - .8³) = 6.88 round, which passes between these two pixels. One 12
    // round leaves both white.
    for tile in [0, 1, 2, 6, 7] {
        assert!(near(&at(tile, 1, 1), white) && near(&at(tile, 38, 1), white), "tile {tile}: {:?}", at(tile, 1, 1));
        assert!(near(&at(tile, 2, 2), red) && near(&at(tile, 37, 2), red) && near(&at(tile, 37, 37), red) && near(&at(tile, 2, 37), red), "tile {tile}: {:?}", at(tile, 2, 2));
    }
    for (tile, x, y, want) in [
        (0, 20, 5, red), (0, 20, 20, blue), (1, 20, 20, white), (1, 12, 12, white), (1, 20, 5, red), (2, 20, 20, [127, 127, 255]), (2, 5, 20, red),
        (3, 20, 20, white), (3, 5, 20, white), (3, 9, 20, red), (3, 36, 20, red), (3, 20, 5, red), (3, 20, 2, white),
        (4, 20, 20, [127, 127, 255]), (4, 5, 20, [255, 127, 127]), (5, 20, 20, blue), (5, 5, 20, red), (6, 7, 20, green), (6, 2, 20, red), (6, 20, 20, blue),
        (7, 11, 20, green), (7, 5, 20, red), (7, 20, 20, blue),
    ] {
        assert!(near(&at(tile, x, y), want), "tile {tile} at {x},{y}: {:?}", at(tile, x, y));
    }
}

#[test]
fn corners_rounder_than_half_their_box_and_ellipses_draw_whole() {
    let kid = "<div style='width:60px;height:60px;margin:-10px;background:#00f'></div>";
    let round = "border-radius:32px 0 0 0";
    let boxed = |css: &str, inside: &str| format!("<div style='width:40px;height:40px;box-sizing:border-box;{css}'>{inside}</div>");
    let tiles = [
        boxed(&format!("{round};background:#00f"), ""),
        boxed(&format!("{round};background:linear-gradient(#00f,#00f)"), ""),
        boxed(&format!("{round};background:url(&quot;{HALVES}&quot;) -100px 0/400% 100%"), ""),
        // None of the red shows along the edge.
        boxed(&format!("{round};background:#f00;overflow:hidden"), kid),
        boxed(&format!("{round};background:#00f;border:4px solid #00f"), ""),
        boxed(&format!("{round};background:#00f;overflow:hidden;border:4px solid #00f"), kid),
        boxed(&format!("{round};background:#00f;box-shadow:inset 0 0 0 4px #00f"), ""),
        boxed("height:20px;border-radius:50%;background:#00f", ""),
        boxed("height:20px;border-radius:20px / 10px;overflow:hidden", kid),
        boxed("height:20px;border-radius:50%;background:#00f;color:#00f;font:10px/20px Inter;text-align:center", "ab"),
        boxed("border-radius:0 32px 0 0;background:#00f", ""),
        boxed("border-radius:0 0 32px 0;background:#00f", ""),
        boxed("border-radius:0 0 0 32px;background:#00f", ""),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let (blue, white) = ([0, 0, 255], [255; 3]);
    // How much of a pixel the top left corner with this middle and these radii covers.
    let covered = |[cx, cy]: [f32; 2], [rx, ry]: [f32; 2], x: u32, y: u32| {
        let points = (0..16).flat_map(|i| (0..16).map(move |j| [x as f32 + (i as f32 + 0.5) / 16., y as f32 + (j as f32 + 0.5) / 16.]));
        points.filter(|[px, py]| *px >= cx || *py >= cy || ((px - cx) / rx).hypot((py - cy) / ry) <= 1.).count() as f32 / 256.
    };
    for tile in 0..10 {
        let radii = if tile < 7 { [32.; 2] } else { [20., 10.] };
        for (x, y) in (0..radii[1] as u32).flat_map(|y| (0..radii[0] as u32).map(move |x| (x, y))) {
            let (drawn, want) = (1. - f32::from(at(tile, x, y)[0]) / 255., covered(radii, radii, x, y));
            assert!((drawn - want).abs() < 0.12, "tile {tile} at {x},{y} covers {drawn}, not {want}");
        }
    }
    for tile in 0..7 {
        assert!(near(&at(tile, 7, 7), white) && near(&at(tile, 11, 11), blue) && near(&at(tile, 1, 34), blue) && near(&at(tile, 38, 1), blue) && near(&at(tile, 38, 38), blue), "tile {tile}: {:?}", at(tile, 7, 7));
    }
    for (x, y) in (0..40).flat_map(|y| (0..40).map(move |x| (x, y))) {
        let first = at(0, x, y).0;
        for (tile, x, y) in [(10, 39 - x, y), (11, 39 - x, 39 - y), (12, x, 39 - y)] {
            assert!(near(&at(tile, x, y), [first[0], first[1], first[2]]), "tile {tile} at {x},{y}: {:?}, not {first:?}", at(tile, x, y));
        }
    }
    for tile in 7..10 {
        assert!(near(&at(tile, 3, 3), white) && near(&at(tile, 36, 16), white) && near(&at(tile, 20, 1), blue) && near(&at(tile, 1, 10), blue), "tile {tile}: {:?}", at(tile, 3, 3));
    }
}

#[test]
fn barely_elliptical_corners_look_like_round_ones() {
    let kid = "<div style='width:60px;height:60px;margin:-10px;background:linear-gradient(#0f0,#00f)'></div>";
    let looks = [
        ("background:#00f", ""),
        ("background:#00f;border:4px solid #0f0", ""),
        ("border:4px solid rgba(255,0,0,.5)", ""),
        ("background:#00f;border:4px solid #0f0;overflow:hidden", kid),
        ("background:linear-gradient(#0f0,#00f)", ""),
        ("overflow:hidden", kid),
        ("background:#fff;box-shadow:inset 3px 2px 0 1px #f00", ""),
        ("background:#fff;box-shadow:inset 3px 2px 6px 1px #f00", ""),
        ("background:#fff;border:3px solid #00f;box-shadow:inset 0 0 8px 2px #f00", ""),
        ("background:#00f;box-shadow:2px 2px 6px #f00", ""),
        ("box-shadow:2px 2px 6px #f00", ""),
        ("box-shadow:0 0 0 2px #f00", ""),
        ("background:#00f;outline:2px solid #f00;outline-offset:1px", ""),
        ("background:#00f;filter:brightness(.5);box-shadow:2px 2px 6px #f00", ""),
        ("background:#00f;opacity:.5;border:4px solid #0f0;box-shadow:2px 2px 6px #f00", ""),
    ];
    let boxed = |radius: &str, (css, inside): (&str, &str)| format!("<div style='width:40px;height:40px;overflow:hidden'><div style='position:absolute;left:5px;top:5px;width:30px;height:30px;box-sizing:border-box;border-radius:{radius};{css}'>{inside}</div></div>");
    let tiles: Vec<_> = looks.iter().flat_map(|look| ["10px", "10px / 10.05px"].map(|radius| boxed(radius, *look))).collect();
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    for (i, (css, _)) in looks.iter().enumerate() {
        for (x, y) in (0..40).flat_map(|y| (0..40).map(move |x| (x, y))) {
            let (round, ellipse) = (at(i * 2, x, y), at(i * 2 + 1, x, y));
            assert!(round.0.iter().zip(ellipse.0).all(|(a, b)| a.abs_diff(b) <= 16), "{css} at {x},{y}: {round:?} and {ellipse:?}");
        }
    }
}

#[test]
fn blur_before_brightness_brightens_the_blurred_edge() {
    let half = "<div style='position:absolute;left:0;top:0;width:20px;height:40px;background:#000'></div><div style='position:absolute;left:20px;top:0;width:20px;height:40px;background:#fff'></div>";
    let tiles = [
        format!("<div style='width:40px;height:40px;overflow:hidden;filter:blur(4px) brightness(2)'>{half}</div>"),
        format!("<div style='width:40px;height:40px;overflow:hidden;filter:brightness(2) blur(4px)'>{half}</div>"),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let blur_then_bright = at(0, 20, 20).0[0];
    let bright_then_blur = at(1, 20, 20).0[0];
    assert!(blur_then_bright >= 220, "blur(4px) brightness(2) must brighten the 50% blurred seam toward white, got {blur_then_bright}");
    assert!(bright_then_blur <= 160, "brightness(2) blur(4px) clamps before blurring, got {bright_then_blur}");
}

#[test]
fn blended_background_cache_tracks_color_clip_with_trailing_none() {
    let tiles = [
        "<div style='width:40px;height:40px;box-sizing:border-box;padding:10px;background-color:#ff0000;background-image:linear-gradient(transparent,transparent);background-clip:border-box,content-box;background-blend-mode:multiply'></div>",
        "<div style='width:40px;height:40px;box-sizing:border-box;padding:10px;background-color:#ff0000;background-image:linear-gradient(transparent,transparent),none;background-clip:border-box,content-box;background-blend-mode:multiply'></div>",
    ];
    let Some(at) = tiles_or_skip(&tiles) else { return };
    assert!(near(&at(0, 4, 4), [255, 0, 0]), "single-layer clip keeps border-box red in padding: {:?}", at(0, 4, 4));
    assert!(near(&at(1, 4, 4), [255, 255, 255]), "trailing none selects content-box clip, leaving padding white: {:?}", at(1, 4, 4));
    assert!(near(&at(1, 20, 20), [255, 0, 0]), "content box stays red: {:?}", at(1, 20, 20));
}

#[test]
fn blended_backgrounds_end_at_the_inner_corners_of_their_boxes() {
    let boxed = |css: &str| format!("<div style='width:40px;height:40px;box-sizing:border-box;{css}'></div>");
    let circle = "padding:8px;border-radius:20px;background:linear-gradient(red, red) content-box white;background-blend-mode";
    let looks = [
        circle.to_owned(),
        // The color ends there too, and so do corners that aren't round.
        "padding:8px;border-radius:20px;background:linear-gradient(transparent,transparent), #f00 content-box;background-blend-mode".to_owned(),
        "padding:4px 8px;border-radius:20px 8px 20px 0 / 12px 20px 16px 0;background:linear-gradient(red,red) content-box, #ff0 border-box;background-blend-mode".to_owned(),
        "border:8px dashed transparent;border-radius:20px;background:linear-gradient(red,red) padding-box, #ff0 padding-box;background-blend-mode".to_owned(),
        // Nothing but the corners differs from the first.
        circle.replace("border-radius:20px", "border-radius:0"),
        circle.replace("border-radius:20px", "border-radius:20px 0"),
        // Nothing but the corners of the image, and then of the color, differs in each of these pairs.
        "padding:8px;border-radius:20px;background:linear-gradient(red,red) content-box, #ff0;background-blend-mode".to_owned(),
        "padding:8px;border-radius:0;background:linear-gradient(red,red) content-box, #ff0;background-blend-mode".to_owned(),
        "padding:8px;border-radius:0;background:linear-gradient(transparent,transparent), #f00 content-box;background-blend-mode".to_owned(),
    ];
    let tiles: Vec<_> = looks.iter().flat_map(|look| ["multiply", "normal"].map(|mode| boxed(&format!("{look}:{mode}")))).collect();
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let (red, white) = ([255, 0, 0], [255; 3]);
    for (look, corner) in [(0, white), (1, white), (3, white), (4, red), (5, white), (6, [255, 255, 0]), (7, red), (8, red)] {
        assert!(near(&at(look * 2, 8, 8), corner), "look {look} at its corner: {:?}", at(look * 2, 8, 8));
        assert!(near(&at(look * 2, 20, 20), red), "look {look} in the middle: {:?}", at(look * 2, 20, 20));
    }
    assert!(near(&at(10, 31, 8), red) && near(&at(10, 8, 31), red) && near(&at(10, 31, 31), white), "each corner has its own radius");
    // Red over white or yellow is the same red either way, so both ways to draw it agree.
    for (look, css) in looks.iter().enumerate() {
        for (x, y) in (0..40).flat_map(|y| (0..40).map(move |x| (x, y))) {
            let (mixed, plain) = (at(look * 2, x, y), at(look * 2 + 1, x, y));
            assert!(mixed.0.iter().zip(plain.0).all(|(a, b)| a.abs_diff(b) <= 48), "{css} at {x},{y}: {mixed:?}, not {plain:?}");
        }
    }
}

/// `inside` on a green tile, and black type to fill in it.
fn filled_type(tag: &str, css: &str, inside: &str) -> String {
    format!("<div style='width:40px;height:40px;background:#0f0'><{tag} style='margin:0;width:40px;height:40px;box-sizing:border-box;font:900 40px/40px Inter;{css}'>{inside}</{tag}></div>")
}

#[test]
fn each_background_layer_is_clipped_to_its_own_box_or_to_the_letters() {
    let text = |css: &str| filled_type("p", &format!("color:transparent;{css}"), "H");
    let tiles = [
        text("line-height:32px;border:4px solid transparent;background:linear-gradient(red, blue) text, white padding-box"),
        // The letters mix with what lies below them.
        text("background:linear-gradient(#f0f,#f0f) text, #ff0;background-blend-mode:multiply"),
        text("background:linear-gradient(#fff,#fff), #00f text"),
        text("background:linear-gradient(#f00,#f00) text, linear-gradient(#ff0,#ff0) 0 0/20px 40px no-repeat"),
        // Only as many clips count as there are layers.
        text("background:linear-gradient(#ff0,#ff0);background-clip:border-box, text"),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let count = |tile: usize, color: [u8; 3], xs: std::ops::Range<u32>| xs.flat_map(|x| (0..40).map(move |y| (x, y))).filter(|&(x, y)| near(&at(tile, x, y), color)).count();
    let (red, green, blue, yellow, white) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [255; 3]);

    assert!(near(&at(0, 20, 6), white) && near(&at(0, 5, 34), white), "white around the letters: {:?}", at(0, 20, 6));
    assert!(near(&at(0, 2, 20), green) && near(&at(0, 20, 38), green), "which ends at the border: {:?}", at(0, 2, 20));
    // The gradient is as tall as the box inside the border.
    let inked: Vec<_> = (4..36).flat_map(|y| (4..36).map(move |x| (x, y))).map(|(x, y)| (y, at(0, x, y).0)).filter(|(_, [_, g, ..])| *g < 8).collect();
    assert!(inked.len() > 80, "letters in the gradient: {}", inked.len());
    assert!(inked.iter().all(|(y, [r, _, b, _])| (f32::from(*b) - (*y as f32 - 3.5) / 32.0 * 255.0).abs() < 12.0 && r.abs_diff(255 - b) < 12), "{inked:?}");

    assert!(count(1, red, 0..40) > 120 && count(1, yellow, 0..40) > 400 && count(1, [255, 0, 255], 0..40) == 0, "{}, {}", count(1, red, 0..40), count(1, yellow, 0..40));
    assert_eq!(count(2, white, 0..40), 1600, "a layer on the box covers the letters below it");
    assert!(count(3, red, 0..40) > 120 && count(3, yellow, 0..20) > 200 && count(3, green, 20..40) > 200, "{}, {}, {}", count(3, red, 0..40), count(3, yellow, 0..20), count(3, green, 20..40));
    assert_eq!((count(4, yellow, 0..40), count(4, blue, 0..40)), (1600, 0));
}

#[test]
fn letters_show_the_layers_above_and_below_their_own_once() {
    let text = |css: &str| filled_type("p", &format!("color:transparent;{css}"), "H");
    let bare = |css: &str| filled_type("p", css, "");
    let tiles = [
        text("background:linear-gradient(#f00,#f00) 0 0/20px 40px no-repeat, linear-gradient(#00f,#00f) text, #ff0"),
        // Where the letters are, see-through layers look as they do on a box without the clip.
        text("background:linear-gradient(#f008,#f008) text, #00f8"), bare("background:linear-gradient(#f008,#f008), #00f8"),
        text("background:linear-gradient(#f008,#f008), linear-gradient(#00f8,#00f8) text"), bare("background:linear-gradient(#f008,#f008), linear-gradient(#00f8,#00f8)"),
        text("background:linear-gradient(#f008,#f008) text, #00f8;background-blend-mode:screen"), bare("background:linear-gradient(#f008,#f008), #00f8;background-blend-mode:screen"),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let count = |tile: usize, color: [u8; 3], xs: std::ops::Range<u32>| xs.flat_map(|x| (0..40).map(move |y| (x, y))).filter(|&(x, y)| near(&at(tile, x, y), color)).count();
    assert_eq!((count(0, [255, 0, 0], 0..20), count(0, [0, 0, 255], 0..20)), (800, 0), "the layer on top covers its letters");
    assert!(count(0, [0, 0, 255], 20..40) > 60 && count(0, [255, 255, 0], 20..40) > 200, "and the others show beside it");
    for tile in [1, 3, 5] {
        let [letter, around] = [at(tile + 1, 20, 20).0, at(tile, 20, 3).0].map(|[r, g, b, _]| [r, g, b]);
        assert!(!near(&image::Rgba([letter[0], letter[1], letter[2], 255]), around), "tile {tile}: {letter:?} on {around:?}");
        assert!(count(tile, letter, 0..40) > 120 && count(tile, around, 0..40) > 400, "tile {tile}: {letter:?} on {around:?}, {}, {}", count(tile, letter, 0..40), count(tile, around, 0..40));
    }
}

#[test]
fn inline_letters_are_filled_over_their_own_chip() {
    let chip = |css: &str| filled_type("p", "color:#000", &format!("<span style='color:transparent;padding:0 4px;{css}'>I</span>"));
    let tiles = [
        chip("background:linear-gradient(#f00,#f00) text, #ff0"), chip("background:#00f text"),
        // What a layer with a blend mode finds behind it is the box without the letters.
        "<div style='position:relative;width:40px;height:40px;background:linear-gradient(red,red) text, linear-gradient(#ff0,#ff0)'><div style='position:absolute;inset:0;background:#fff;mix-blend-mode:difference'></div></div>".to_owned(),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let count = |tile: usize, color: [u8; 3]| (0..40).flat_map(|x| (0..40).map(move |y| (x, y))).filter(|&(x, y)| near(&at(tile, x, y), color)).count();
    let (red, green, blue, yellow) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]);
    assert!(count(0, red) > 60 && count(0, yellow) > 60, "red letters on yellow: {}, {}", count(0, red), count(0, yellow));
    assert!(count(1, blue) > 60 && near(&at(1, 1, 20), green), "a color for the letters draws no chip: {}, {:?}", count(1, blue), at(1, 1, 20));
    assert!(near(&at(2, 20, 20), blue), "{:?}", at(2, 20, 20));
}

#[test]
fn inline_backgrounds_draw_behind_the_letters_on_each_line() {
    let boxed = |css: &str, inside: &str| filled_type("p", "color:#000", &format!("<span style='color:transparent;{css}'>{inside}</span>"));
    let tiles = [
        boxed("padding:0 4px;background:linear-gradient(red,red) text,linear-gradient(yellow,yellow)", "I"),
        // It takes neither padding nor letters to fill.
        boxed("background:linear-gradient(red,red) text,linear-gradient(yellow,yellow)", "I"),
        boxed("background:linear-gradient(yellow,yellow)", "I"),
        // The color, the backgrounds and the border stack in this order, and an inner box covers an outer one.
        boxed("padding:0 8px;border:4px solid #00f;background:linear-gradient(yellow,yellow) content-box,#f00", "I"),
        boxed("padding:0 8px;background:linear-gradient(yellow,yellow)", "<b style='padding:0 1px;background:#00f'>I</b>"),
        // Each line has a part of the box. Only the first has its left side and only the last its right.
        filled_type("p", "font-size:16px;line-height:20px", "<span style='color:transparent;padding:0 6px;background:linear-gradient(yellow,yellow) content-box,#f00'>I<br>I</span>"),
        // Unpadded inline text with a text-clipped gradient and a solid box color keeps both.
        boxed("background:linear-gradient(red,red) text,#ff0", "H"),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let count = |tile: usize, color: [u8; 3]| (0..40).flat_map(|x| (0..40).map(move |y| (x, y))).filter(|&(x, y)| near(&at(tile, x, y), color)).count();
    let (red, green, blue, yellow) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]);
    assert!(near(&at(0, 1, 20), yellow), "yellow in the padding: {:?}", at(0, 1, 20));
    assert!(count(0, red) > 60 && count(0, yellow) > 60, "red letters on yellow: {}, {}", count(0, red), count(0, yellow));
    assert!(near(&at(0, 38, 20), green), "and nothing past the box: {:?}", at(0, 38, 20));
    assert!(count(1, red) > 60 && count(1, yellow) > 60, "without padding: {}, {}", count(1, red), count(1, yellow));
    assert!(count(2, yellow) > 200 && count(2, green) > 200, "without letters to fill: {}, {}", count(2, yellow), count(2, green));
    assert_eq!([1, 6, 12].map(|x| at(3, x, 20).0[..3].to_vec()), [blue, red, yellow].map(|c| c.to_vec()), "border, padding, content");
    assert_eq!([2, 12].map(|x| at(4, x, 20).0[..3].to_vec()), [yellow, blue].map(|c| c.to_vec()), "an inner box over an outer one");
    assert!(near(&at(5, 2, 10), red) && near(&at(5, 1, 30), yellow), "the left side: {:?}, {:?}", at(5, 2, 10), at(5, 1, 30));
    assert!((0..40).all(|x| !near(&at(5, x, 10), red) || x < 6) && (4..40).any(|x| near(&at(5, x, 30), red)), "the right side");
    assert!(count(6, red) > 60 && count(6, yellow) > 60, "unpadded text gradient over solid box color: {}, {}", count(6, red), count(6, yellow));
}

#[test]
fn an_inline_picture_of_one_color_draws_where_the_color_does() {
    let hebrew = "\u{5d0}\u{5d1}\u{5d2}\u{5d3} \u{5d4}\u{5d5}\u{5d6}\u{5d7} \u{5d8}\u{5d9}\u{5db}\u{5dc} \u{5de}\u{5e0}\u{5e1}\u{5e2}";
    let latin = "wrapped chip that goes on";
    let chip = |dir: &str, inside: &str| format!("<p style='direction:{dir}'>One <span style='padding:0 20px 0 6px;border-radius:8px;border:2px solid #00f;background:COLOR'>{inside}</span> end</p>");
    let rows = [
        chip("ltr", latin), chip("rtl", latin), chip("ltr", hebrew), chip("rtl", hebrew),
        chip("ltr", "outer <b style='padding:0 6px;background:#fff'>in</b> side"),
    ].concat();
    let draw = |color: &str| {
        let base = Document::empty("chips", "Chips", 0.);
        let html = format!("<style>p{{margin:0;width:180px;font:700 20px/30px Inter}}</style><main style='width:180px;background:#fff'>{}</main>", rows.replace("COLOR", color));
        let plan = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let doc = base.apply(&sheet_model::Transaction::new("Chips", plan.operations)).expect("insert").document;
        capture_or_skip(doc, &opts(None, 1.0)).map(|page| decode(&page))
    };
    let (Some(plain), Some(picture)) = (draw("#0c0"), draw("linear-gradient(#0c0,#0c0)")) else { return };
    assert_eq!(plain.dimensions(), picture.dimensions());
    assert!(plain.pixels().filter(|p| near(p, [0, 204, 0])).count() > 5_000, "the chips show");
    let apart: Vec<_> = plain.enumerate_pixels().filter(|&(x, y, p)| p.0.iter().zip(picture.get_pixel(x, y).0).any(|(a, b)| a.abs_diff(b) > 48))
        .map(|(x, y, p)| (x, y, p.0, picture.get_pixel(x, y).0)).collect();
    assert!(apart.is_empty(), "{} pixels: {:?}", apart.len(), &apart[..apart.len().min(8)]);
}

#[test]
fn letters_in_a_later_frame_are_filled_with_their_own_background() {
    let text = "<p id='late' style='position:absolute;left:0;top:0;margin:0;font:900 40px/40px Inter'><span style='color:transparent;background:linear-gradient(#f0f,#f0f) text'>H</span></p>";
    // Frames without anything in common are recorded apart, then joined as one page.
    let doc = multi_frame("", text);
    let (styled, layout, mut lists) = lay_out_recorded(&doc, &None, no_images());
    let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, media: &NoMedia, images: no_images(), skip: None, scale: 1. };
    let holds = |b: &sheet_layout::LaidBox| matches!(&b.content, sheet_layout::Content::Text(run) if run.text == "H");
    let at = layout.boxes.iter().position(|b| holds(b)).expect("text");
    let root = *layout.boxes[0].children.iter().rfind(|&&root| root < at).expect("frame");
    assert!(root > layout.boxes[0].children[0], "a later frame");
    let from = [layout.boxes[at].rect[0], layout.boxes[at].rect[1]];
    let views = vec![
        paint.boxed_with(root, from, &|_| None, &|_, _, _, e| e).expect("direct"),
        lists.paint(&paint, root, from, &|_| None, &|_, _, _, e| e).expect("replay"),
    ];
    let Some((drawn, _)) = window_or_skip(views) else { return };
    let inked = |pixels: &[u8]| pixels.chunks(4).filter(|p| p[0] > 240 && p[1] < 16 && p[2] > 240).count();
    assert!(inked(&drawn[0]) > 60, "the letters show: {}", inked(&drawn[0]));
    assert_eq!(inked(&drawn[1]), inked(&drawn[0]));
}

#[test]
fn a_layer_mixes_with_a_clipped_color_only_where_it_shows() {
    let layer = "<div style='position:absolute;inset:0;background:#fff;mix-blend-mode:difference'></div>";
    let over = |inside: &str| format!("<div style='position:absolute;inset:0'>{inside}</div>");
    let clipped = |css: &str, inside: &str| format!("<div style='position:relative;box-sizing:border-box;width:40px;height:40px;padding:10px;{css}'>{inside}</div>");
    let on = |inside: &str| format!("<div style='position:relative;width:40px;height:40px;background:#0f0'>{inside}</div>");
    let red_inside = "background:#f00 content-box";
    let tiles = [
        on(&clipped(red_inside, layer)),
        on(&clipped("background:rgba(255,0,0,.5) content-box", layer)),
        on(&clipped("border:4px dashed transparent;padding:6px;background:#f00 padding-box", &layer.replace("inset:0", "inset:-4px"))),
        // Letters are the only part of the box this color shows in, and there are none.
        on(&clipped("background:#f00 text", layer)),
        // One that fills the box still hides what is behind it.
        on(&clipped("background:#f00", layer)),
        // Whatever else is behind the box shows beside the color too.
        on(&format!("<div style='position:absolute;inset:0;background:#000'></div>{}", clipped(red_inside, layer))),
        // A second layer finds the first behind it, mixed with the same colors.
        on(&format!("{}{}", over(&clipped(red_inside, layer)), over(layer))),
        on(&clipped(red_inside, &format!("<div style='position:relative;width:20px;height:20px'>{}{}</div>", over(layer), over(layer)))),
        on(&clipped(red_inside, &format!("{}{}", over(layer), over(layer)))),
        on(&clipped(red_inside, &format!("<div style='position:absolute;inset:0;background:rgba(0,0,255,.5)'>{layer}</div>{}", over(layer)))),
        on(&clipped(red_inside, &format!("<div style='position:absolute;inset:0;background:linear-gradient(rgba(255,255,255,.5),rgba(255,255,255,.5)),rgba(0,0,255,.5)'>{layer}</div>{}", over(layer)))),
    ];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let (red, green, magenta, cyan, white) = ([255, 0, 0], [0, 255, 0], [255, 0, 255], [0, 255, 255], [255; 3]);
    let wants = [
        (magenta, cyan), (magenta, [128, 128, 255]), (magenta, cyan), (magenta, magenta), (cyan, cyan), (white, cyan), (green, red), (green, red), (green, red), ([0, 128, 128], [128, 0, 128]), ([128, 191, 191], [191, 128, 191]),
    ];
    for (tile, (padding, content)) in wants.into_iter().enumerate() {
        // Tiles 9 and 10 nest two `packed()` blend shaders (each scaled 0.5x horizontally), so sample
        // the middle of their 10px padding strip instead of 2px from the tile boundary.
        let sides = if tile >= 9 { [(5, 20), (34, 20), (20, 5), (20, 34)] } else { [(2, 20), (37, 20), (20, 2), (20, 37)] };
        for (x, y) in sides {
            assert!(near(&at(tile, x, y), padding), "tile {tile} beside its color at {x},{y}: {:?}", at(tile, x, y));
        }
        assert!(near(&at(tile, 20, 20), content), "tile {tile} on its color: {:?}", at(tile, 20, 20));
    }
    // With nothing below the box, the layer beside its color keeps its own.
    let base = Document::empty("frame", "Frame", 0.);
    let html = format!("<main style='position:relative;box-sizing:border-box;width:40px;height:40px;padding:10px;{red_inside}'>{}</main>", layer.replace("#fff", "#00f").replace("difference", "darken"));
    let plan = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = base.apply(&sheet_model::Transaction::new("Frame", plan.operations)).expect("insert").document;
    let page = decode(&capture_or_skip(doc, &opts(None, 1.0)).expect("frame"));
    assert!(near(page.get_pixel(2, 20), [0, 0, 255]) && near(page.get_pixel(20, 20), [0; 3]), "{:?}, {:?}", page.get_pixel(2, 20), page.get_pixel(20, 20));
}

#[test]
fn clipped_split_border_box_keeps_inset_shadow() {
    let tiles = [
        "<div style='width:40px;height:40px;box-sizing:border-box;overflow:hidden;border:4px dashed #0000ff;background:#ffffff;box-shadow:inset 0 0 0 8px #ff0000'></div>",
        "<div style='width:40px;height:40px;box-sizing:border-box;border:4px dashed #0000ff;background:#ffffff;box-shadow:inset 0 0 0 8px #ff0000'></div>",
    ];
    let Some(at) = tiles_or_skip(&tiles) else { return };
    for tile in 0..2 {
        assert!(near(&at(tile, 2, 20), [255, 255, 255]), "tile {tile}: dash gap outside padding box stays white: {:?}", at(tile, 2, 20));
        assert!(near(&at(tile, 6, 20), [255, 0, 0]), "tile {tile}: inset shadow starts at padding edge x=4: {:?}", at(tile, 6, 20));
        assert!(near(&at(tile, 10, 20), [255, 0, 0]), "tile {tile}: 8px inset shadow reaches x=12 from padding edge: {:?}", at(tile, 10, 20));
        assert!(near(&at(tile, 20, 20), [255, 255, 255]), "tile {tile}: center stays white: {:?}", at(tile, 20, 20));
    }
}

/// A 40 by 40 white tile with `box_` on it, painted as the canvas paints it.
fn painted_tile(box_: &str) -> rune::El {
    let html = format!("<main style='width:40px;height:40px;position:relative;background:#fff'>{box_}</main>");
    let base = Document::empty("tile", "Tile", 0.0);
    let plan = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = base.apply(&sheet_model::Transaction::new("Tile", plan.operations)).expect("insert").document;
    let images = no_images();
    let (styled, layout) = lay_out(&doc, &None, images);
    let frames = Frames::default();
    let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, images, media: &frames, skip: None, scale: 1.0 };
    let root = layout.boxes[0].children[0];
    let [x, y, ..] = layout.boxes[root].rect;
    paint.boxed(root, [x, y], &|_| None).expect("the tile draws")
}

#[test]
fn the_element_that_blurs_is_the_one_kept_as_a_texture() {
    // From the first blur of the filter to the last, whether Rune may keep each.
    fn blurs(e: &rune::El, kept: &mut Vec<bool>) {
        for child in &e.children {
            blurs(child, kept);
        }
        if e.vis.blur > 0.0 {
            kept.push(e.vis_flags.cache());
        } else {
            assert!(!e.vis_flags.cache(), "only a blur is worth a texture");
        }
    }
    for (css, want) in [
        ("filter:blur(4px)", &[true][..]),
        ("overflow:hidden;border-radius:6px;box-shadow:2px 2px 6px #00f;filter:blur(4px)", &[true]),
        ("opacity:.5;mix-blend-mode:multiply;clip-path:circle(8px);filter:blur(4px)", &[true]),
        // Colors before the blur are in the texture, and colors after it work on the texture.
        ("filter:brightness(.5) blur(4px)", &[true]), ("filter:saturate(.5) blur(4px)", &[true]),
        ("filter:blur(4px) brightness(.5)", &[true]), ("filter:blur(4px) invert(1) blur(2px)", &[true, true]),
        // Rune would not draw a texture while only a shadow around an element in it shows.
        ("filter:blur(4px) drop-shadow(30px 0 2px #00f)", &[true]), ("filter:drop-shadow(30px 0 2px #00f) blur(4px)", &[false]),
        ("filter:blur(4px) drop-shadow(30px 0 #00f) blur(2px)", &[true, false]),
        ("box-shadow:30px 0 #00f;filter:blur(4px) invert(1) blur(2px)", &[true, false]),
        ("border-radius:2px;box-shadow:0 0 0 9px #00f;filter:blur(4px)", &[false]),
        ("backdrop-filter:blur(4px);filter:blur(4px)", &[false]), ("filter:brightness(.5)", &[]),
    ] {
        let mut kept = Vec::new();
        blurs(&painted_tile(&format!("<div style='width:20px;height:20px;background:#f00;{css}'></div>")), &mut kept);
        assert_eq!(kept, want, "{css}");
    }
}

/// Draws each of `views` a few times in one 40 by 40 window, as Rune keeps textures only from frame
/// to frame. Gives the last pixels of each, with the textures the window kept in the end.
fn window_or_skip(views: Vec<rune::El>) -> Option<(Vec<Vec<u8>>, usize)> {
    use rune::render::{OFFSCREEN_FORMAT, Offscreen, Renderer};
    if sheet_shaders::gpu::cpu_only() {
        return None;
    }
    let gpu = match sheet_shaders::gpu::offscreen_gpu() {
        Ok(gpu) if sheet_shaders::gpu::is_warp(&gpu) => return None,
        Ok(gpu) => gpu,
        Err(why) if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() => {
            eprintln!("skipping: no GPU ({why})");
            return None;
        }
        Err(why) => panic!("gpu: {why}"),
    };
    let count = views.len();
    let mut rt = rune::Runtime::new((views, 0), |(views, at): &(Vec<rune::El>, usize), _| views[*at].clone(), (40.0, 40.0), rune::Env::new(false, 1.0));
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let target = Offscreen::new(&gpu.device, 40, 40);
    let mut drawn = Vec::new();
    for at in 0..count {
        rt.state.1 = at;
        rt.invalidate();
        for frame in 0..3 {
            rt.frame((at * 3 + frame) as f64);
            renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
        }
        drawn.push(target.read(&gpu.device));
    }
    Some((drawn, rt.core_mut().text.atlas.resident_caches.len()))
}

/// `e` drawn anew in every frame.
fn unkept(mut e: rune::El) -> rune::El {
    fn clear(e: &mut rune::El) {
        e.vis_flags.set(rune::el::VisualFlags::CACHE, false);
        e.children.iter_mut().for_each(clear);
    }
    clear(&mut e);
    e
}

fn most_apart(a: &[u8], b: &[u8]) -> Option<u8> {
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max()
}

#[test]
fn a_kept_blur_draws_as_a_live_one_through_every_other_filter() {
    // One step of the filter changes while the texture is kept.
    for [from, to] in [
        ["blur(3px)", "blur(5px)"],
        ["blur(3px) brightness(.9)", "blur(3px) brightness(.2)"], ["brightness(.9) blur(3px)", "brightness(.2) blur(3px)"],
        ["blur(3px) invert(1)", "blur(3px) hue-rotate(90deg)"], ["invert(1) blur(3px)", "hue-rotate(90deg) blur(3px)"],
        ["blur(3px) drop-shadow(9px 9px 0 #00f)", "blur(3px) drop-shadow(-6px 9px 0 #0a0)"],
        ["drop-shadow(9px 9px 0 #00f) blur(3px)", "drop-shadow(-6px 9px 0 #0a0) blur(3px)"],
        ["blur(3px) brightness(.5)", "brightness(.5) blur(3px) drop-shadow(9px 9px 0 #00f)"],
    ] {
        let tiles = || [from, to].map(|filter| {
            painted_tile(&format!("<div style='position:absolute;left:10px;top:10px;width:20px;height:20px;background:linear-gradient(90deg,#fc8 50%,#840 50%);filter:{filter}'></div>"))
        });
        let Some((kept, textures)) = window_or_skip(tiles().into()) else { return };
        let Some((redrawn, none)) = window_or_skip(tiles().map(unkept).into()) else { return };
        assert_eq!((textures > 0, none), (!from.starts_with("drop-shadow"), 0), "{from} to {to}");
        assert_ne!(redrawn[0], redrawn[1], "{from} to {to} changes something");
        for (filter, (kept, redrawn)) in [from, to].iter().zip(kept.iter().zip(&redrawn)) {
            assert!(most_apart(kept, redrawn) <= Some(2), "{from} to {to}: {filter} is off by {:?}", most_apart(kept, redrawn));
        }
    }
}

#[test]
fn shadows_show_while_the_blurred_box_that_casts_them_is_out_of_view() {
    for css in [
        "filter:blur(2px) drop-shadow(75px 0 #00f)", "filter:drop-shadow(75px 0 #00f) blur(2px)", "filter:blur(2px) drop-shadow(75px 0 #00f) blur(2px)",
        "box-shadow:75px 0 #00f;filter:blur(2px)", "box-shadow:75px 0 #00f;filter:blur(2px) hue-rotate(20deg) blur(2px)",
        "border-radius:2px;box-shadow:75px 0 0 3px #00f;filter:blur(2px)",
    ] {
        let tile = || painted_tile(&format!("<div style='position:absolute;left:-65px;top:10px;width:20px;height:20px;background:#f00;{css}'></div>"));
        let Some((kept, _)) = window_or_skip(vec![tile()]) else { return };
        let Some((redrawn, _)) = window_or_skip(vec![unkept(tile())]) else { return };
        let middle = &redrawn[0][(20 * 40 + 20) * 4..][..3];
        assert!(middle[2] > 200 && middle[0] < 100, "{css}: the shadow falls in view: {middle:?}");
        assert!(most_apart(&kept[0], &redrawn[0]) <= Some(2), "{css} is off by {:?}", most_apart(&kept[0], &redrawn[0]));
    }
}

#[test]
fn elliptical_radii_apply_to_inline_backgrounds_and_svg_export() {
    // SVG export carries both axes of elliptical corners (`200x40` with `border-radius: 50%` -> `100` and `20`).
    let base = Document::empty("ell", "Ell", 0.0);
    let html = r#"<main style="width:200px;height:40px;background:#f00;border-radius:50%"></main>"#;
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = base.apply(&sheet_model::Transaction::new("Ell", plan.operations)).expect("apply").document;
    let out = crate::vector::svg(Arc::new(doc), &opts(None, 1.0)).expect("svg");
    assert!(out.svg.contains(r##"width="200" height="40" rx="100" ry="20" fill="#ff0000""##), "expected elliptical radii 100 and 20 in svg: {}", out.svg);

    // Inline span keeps both axes of `border-radius: 40px / 10px` through layout and chip painting.
    let base = Document::empty("inline-ell", "InlineEll", 0.0);
    let html = r#"<main style="width:160px;height:40px;background:#fff;font:16px/40px sans-serif"><span style="padding:0 36px;background:linear-gradient(#f00,#f00);border-radius:40px / 10px;color:transparent">wide</span></main>"#;
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = base.apply(&sheet_model::Transaction::new("InlineEll", plan.operations)).expect("apply").document;
    let (_styled, layout) = lay_out(&doc, &None, no_images());
    let ibox = layout.boxes.iter().find_map(|b| match &b.content {
        sheet_layout::Content::Text(run) => run.boxes.first().cloned(),
        _ => None,
    }).expect("inline box");
    assert_eq!(crate::text_host::fixed_radii(&ibox), Some([[40.0, 10.0]; 4]));

    // Vertical writing mode keeps physical `[rx, ry]` axes on turned inline fragments.
    let base = Document::empty("vert-ell", "VertEll", 0.0);
    let html = r#"<main style="width:60px;height:160px;writing-mode:vertical-rl;font:16px/40px sans-serif"><span style="padding:0 12px;background:#f00;border-radius:40px / 10px">tall</span></main>"#;
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = base.apply(&sheet_model::Transaction::new("VertEll", plan.operations)).expect("apply").document;
    let (_styled, layout) = lay_out(&doc, &None, no_images());
    let (run, size) = layout.boxes.iter().find_map(|b| match &b.content {
        sheet_layout::Content::Text(run) if !run.boxes.is_empty() && run.is_vertical() => Some((run, [b.rect[2], b.rect[3]])),
        _ => None,
    }).expect("vertical text run");
    let parts = crate::text_host::box_fragments(run, size);
    assert!(!parts.is_empty(), "vertical inline fragment");
    assert!(parts.iter().all(|part| part.corners == [[40.0, 10.0]; 4]), "expected physical [40, 10] radii: {:?}", parts.iter().map(|p| p.corners).collect::<Vec<_>>());
}

#[test]
fn phone_previews_include_contrasting_status_icons_without_changing_artwork() {
    use sheet_model::frames::{IPHONE_18_PRO, PIXEL_11};

    for (preset, header, cy, light_clock, light_icons) in [
        (IPHONE_18_PRO, "background:#fff", 29, false, false),
        (PIXEL_11, "background:linear-gradient(#111,#222)", 32, true, true),
        (PIXEL_11, "display:inline-block;width:100%;background:#000", 32, true, true),
        (PIXEL_11, "background:#000;background-image:linear-gradient(white,white);background-size:100% 1px;background-repeat:no-repeat", 32, true, true),
        (IPHONE_18_PRO, "background:#000;background-image:linear-gradient(white,white);background-size:50% 10px;background-position:right top;background-repeat:repeat-y", 29, true, false),
    ] {
        let content = format!("<div style='height:100px;{header}'></div>");
        check_phone_header(preset, &content, cy, light_clock, light_icons);
    }
}

#[test]
fn phone_contrast_includes_unclipped_descendants_with_parent_opacity() {
    for (style, light) in [("overflow:visible", true), ("overflow:hidden", false), ("overflow:visible;opacity:0.1", false)] {
        let content = format!("<div style='height:120px'></div><div style='position:relative;height:100px;{style}'>
            <div style='position:absolute;top:-120px;width:100%;height:100px;background:black'></div></div>");
        check_phone_header(sheet_model::frames::PIXEL_11, &content, 32, light, light);
    }
}

#[test]
fn phone_contrast_uses_the_blended_background() {
    for (images, mode, light) in [
        ("radial-gradient(white,white)", "multiply", true),
        ("radial-gradient(white,white)", "normal", false),
        ("linear-gradient(white,white),linear-gradient(black,black)", "multiply,screen", true),
    ] {
        let content = format!("<div style='height:100px;background:#000;background-image:{images};background-blend-mode:{mode}'></div>");
        check_phone_header(sheet_model::frames::IPHONE_18_PRO, &content, 29, light, light);
    }
}

fn check_phone_header(preset: sheet_model::frames::FramePreset, header: &str, cy: u32, light_clock: bool, light_icons: bool) {
    use sheet_model::frames::{FrameSpec, frame_node_with_device};
    use sheet_model::{Operation, Transaction, html::Target};
    use crate::capture::{PreviewOptions, preview};

    let frame = frame_node_with_device(FrameSpec {
        name: "Screen", parent: None, order: 1., width: preset.width, height: preset.height, left: 80., top: 80.,
    }, preset.device());
    let id = frame.id().to_owned();
    let doc = Document::empty("d", "Mobile", 0.).apply(&Transaction::new("Insert", vec![Operation::NodeInsert { node: frame }])).unwrap().document;
    let html = format!("<main style='height:100%'>{header}</main>");
    let plan = doc.import_html(&html, Target::Append { parent: Some(&id) }).unwrap();
    let doc = Arc::new(doc.apply(&Transaction::new("Content", plan.operations)).unwrap().document);
    let opts = CaptureOptions { root: Some(&id), width: 1440., pixel_ratio: 1., format: ImageFormat::Png, images: no_images() };
    let request = PreviewOptions::new(1., None, None).unwrap().with_devices();
    let shown = match preview(doc.clone(), &opts, request) {
        Err(CaptureError::Gpu(_)) if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() => return,
        result => decode(&result.expect("phone preview").image),
    };
    let clean = decode(&capture(doc, &opts).expect("artwork export"));
    assert_eq!(shown.dimensions(), (preset.width as u32, preset.height as u32));
    assert_eq!(shown.dimensions(), clean.dimensions());
    let battery = shown.width() - 47;
    assert_eq!(clean.get_pixel(battery, cy)[0] > 180, !light_icons, "background: {header}");
    assert_eq!(shown.get_pixel(battery, cy)[0] > 180, light_icons, "icons: {header}");
    assert_eq!(clean.get_pixel(55, cy)[0] > 180, !light_clock, "clock background: {header}");
    assert!((20..100).any(|x| (cy-8..cy+8).any(|y| (shown.get_pixel(x, y)[0] > 180) == light_clock)), "clock: {header}");
    assert!(shown.get_pixel(shown.width() / 2, cy)[0] < 30, "camera");
    assert_eq!(shown.rows().nth(70).unwrap().collect::<Vec<_>>(), clean.rows().nth(70).unwrap().collect::<Vec<_>>());
}

#[test]
fn three_scene_transform_matches_the_previous_parent_group_in_stills_and_play() {
    use crate::three::{Renderer, View};
    use sheet_model::three::Scene;
    let data = include_str!("../../sheet-model/tests/fixtures/three.json");
    let fixture = || Scene::parse(data).expect("fixture");
    let mut scene = fixture();
    let mut group = fixture().objects.remove(0);
    group.mesh = None;
    group.rotation = [0., 0., 0.6, 0.8];
    scene.objects[0].parent = Some(0);
    scene.objects.insert(0, group);
    let mut root = fixture().objects.remove(0);
    root.mesh = None;
    root.scale = [1.3, 0.7, 1.];
    root.spin = [0., 1., 0.];
    scene.root = Some(root.transform());
    let mut old = Scene::parse(&serde_json::to_string(&scene).expect("data")).expect("scene");
    old.root = None;
    old.objects[0].parent = Some(0);
    old.objects[1].parent = Some(1);
    old.objects.insert(0, root);
    let (mut current, mut previous) = (Renderer::new(scene), Renderer::new(old));
    for seconds in [0., 0.8] {
        let view = View { seconds, ..View::default() };
        let frame = current.render([128, 128], view).rgba();
        assert!(frame.iter().any(|&v| v != 0));
        assert!(frame == previous.render([128, 128], view).rgba(), "at {seconds}s");
    }
}

#[test]
fn three_stills_are_cached_and_play_uses_depth_orbit_and_zoom() {
    use sheet_model::three::Scene;
    use crate::three::{Renderer, Stills, View};
    let data = include_str!("../../sheet-model/tests/fixtures/three.json");
    let cache = Stills::default();
    let still = || cache.get(data, [128, 128]).expect("still");
    let first = still();
    assert_eq!(first.signature(),still().signature());
    let mut scene = Scene::parse(data).expect("box");
    let mut behind = Scene::parse(data).expect("box").objects.remove(0);
    behind.mesh.as_mut().expect("mesh").color = 255;
    behind.position[2] = -1.;
    scene.objects.push(behind);
    let mut renderer = Renderer::new(scene);
    let frame = renderer.render([128,128],View::default()).rgba();
    let center = (64*128+64)*4;
    assert_eq!(&frame[center..center+4], &[255,102,0,255]);
    assert_eq!(frame[3], 0);
    assert_eq!(frame,first.rgba());
    let turn = renderer.render([128,128],View { yaw: 1., ..Default::default() }).rgba();
    assert_ne!(frame,turn);
    let close = renderer.render([128,128],View { zoom: 2., ..Default::default() }).rgba();
    let count = |rgba: &[u8]| rgba.chunks_exact(4).filter(|p| p[3]>0).count();
    assert!(count(&close)>count(&frame)*3);
    assert_eq!(frame,renderer.render([128,128],View::default()).rgba());

    // Keep alternating between views so stale spans show up in either buffer.
    let live = rune::Pixels::new();
    for _ in 0..3 {
        renderer.present([128,128], View { zoom: 2., ..Default::default() }, &live);
        assert_eq!(live.rgba(), close);
        renderer.present([128,128], View::default(), &live);
        assert_eq!(live.rgba(), frame);
    }
    assert_eq!(first.rgba(), frame);
}

#[test]
fn three_geometry_is_visible_and_can_cross_the_camera_plane() {
    use sheet_model::three::{Geometry::*,Scene};
    use crate::three::{Renderer, View};
    let tau = std::f32::consts::TAU;
    for shape in [
        PlaneGeometry(1.,1.,1,1),SphereGeometry(1.,16,12,0.,tau,0.,tau/2.),
        CylinderGeometry(0.,1.,2.,12,1,false,0.,tau),CylinderGeometry(1.,1.,2.,12,1,false,0.,tau),
        TorusGeometry(1.,0.4,8,32,tau),TorusKnotGeometry(1.,0.35,64,8,2,3),
        OctahedronGeometry(1.,1),IcosahedronGeometry(1.,0),TetrahedronGeometry(1.,0),
    ] {
        let mut scene = Scene::parse(include_str!("../../sheet-model/tests/fixtures/three.json")).expect("scene");
        scene.objects[0].mesh.as_mut().expect("mesh").geometry = shape;
        scene.objects[0].spin = [0.2,0.7,0.];
        let mut renderer = Renderer::new(scene);
        let frame = renderer.render([100,100],View::default()).rgba();
        assert!(frame.chunks_exact(4).filter(|p| p[3]>0).count()>200);
        assert_ne!(frame, renderer.render([100,100],View { seconds: 1., ..Default::default() }).rgba());
    }
    let mut scene = Scene::parse(include_str!("../../sheet-model/tests/fixtures/three.json")).expect("scene");
    scene.camera.position[2] = 0.3;
    let mut renderer = Renderer::new(scene);
    let _ = renderer.render([128,64],View { yaw:1., ..Default::default() });
}

#[test]
#[ignore = "CPU renderer timing, run with --ignored --nocapture"]
fn three_frame_cost() {
    use sheet_model::three::{Geometry, Material, Scene, Light, LightKind};
    use crate::three::{Renderer, View};
    let mut scene = Scene::parse(include_str!("../../sheet-model/tests/fixtures/three.json")).expect("scene");
    let mesh = scene.objects[0].mesh.as_mut().expect("mesh");
    mesh.geometry = Geometry::TorusKnotGeometry(1.,0.32,220,48,2,3);
    mesh.material = Material::MeshStandardMaterial;
    mesh.roughness = 0.4;
    for position in [[3.,5.,4.],[-4.,1.,3.],[1.,2.,-3.]] {
        scene.lights.push(Light { kind:LightKind::DirectionalLight, position, color:0xffffff,
            intensity:2.,distance:0.,decay:2. });
    }
    let mut renderer = Renderer::new(scene);
    let mut times = Vec::new();
    let live = rune::Pixels::new();
    for i in 0..250 {
        let start = std::time::Instant::now();
        renderer.present([1035,816],View { yaw: i as f32 * 0.023, ..Default::default() }, &live);
        if i>=10 { times.push(start.elapsed()); }
    }
    times.sort();
    eprintln!("21,120 triangles, 1035 × 816, 240 frames: median {:?}, p95 {:?}",times[120],times[228]);
}

#[test]
fn three_svg_export_embeds_the_rendered_layer() {
    let data = include_str!("../../sheet-model/tests/fixtures/three.json");
    let svg = svg_of(&format!("<div data-sheet-three='{data}' style='width:120px;height:90px'></div>"));
    assert!(svg.contains("data:image/png;base64,"));
    assert!(!svg.contains("BoxGeometry"));
}

#[test]
fn three_hidden_layers_do_not_warm_the_still_cache() {
    let data = include_str!("../../sheet-model/tests/fixtures/three.json");
    for rule in ["visibility:hidden", "opacity:0"] {
        let doc = Document::empty("hidden", "Hidden", 0.);
        let html = format!("<div data-sheet-three='{data}' style='width:120px;height:90px;{rule}'></div>");
        let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let doc = doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("insert").document;
        let images = Images::default();
        let (styled, layout) = lay_out(&doc, &None, &images);
        let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, media: &NoMedia, images: &images, scale: 1., skip: None };
        assert!(paint.boxed(paint.roots()[0], [0., 0.], &|_| None).is_none());
        assert!(images.three.get().is_none(), "{rule}");
    }
}

/// Simulate a saved document from before scene validation on writes.
fn legacy_three_doc(html: &str) -> (Arc<Document>, String) {
    let doc = Document::empty("invalid", "Scene capture", 0.);
    let html = html.replace(sheet_model::three::ATTRIBUTE, "data-legacy-three");
    let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("insert").document;
    let saved = doc.to_json().replace("data-legacy-three", sheet_model::three::ATTRIBUTE);
    (Arc::new(Document::parse(&saved).expect("legacy document")), plan.roots[0].clone())
}

#[test]
fn three_capture_reports_only_rejected_layers_visible_in_the_current_crop() {
    use crate::capture::{PreviewOptions, SkippedImage, preview};
    let html = r#"<section style="position:relative;width:160px;height:80px;overflow:hidden">
        <div data-sheet-three="{}" style="position:absolute;left:-80px;top:0;width:60px;height:60px;transform:translateX(180px)"></div>
        <div style="width:60px;height:60px;overflow:hidden;position:relative">
            <div data-sheet-three="{}" style="position:absolute;left:100px;top:0;width:60px;height:60px"></div>
        </div>
    </section>"#;
    let (doc, root) = legacy_three_doc(html);
    let id = doc.index().children(&root)[0].clone();
    let images = Images::default();
    let opts = CaptureOptions { root: Some(&root), width: 320., pixel_ratio: 1., format: ImageFormat::Png, images: &images };
    let crop = |left| {
        let request = PreviewOptions::new(1., None, Some([left, 0., 80., 80.])).expect("options");
        Images::failing(|| preview(doc.clone(), &opts, request).expect("capture").skipped_images)
    };
    for _ in 0..2 {
        assert_eq!(crop(80.), (vec![SkippedImage { node_id: id.clone(), reason: "invalid-three-scene" }], true));
        assert_eq!(crop(0.), (vec![], false), "no failure carried to a different region");
    }
}

#[test]
fn three_capture_counts_filtered_pixels_and_preserves_a_gap_before_the_shadow() {
    use crate::capture::{PreviewOptions, preview};
    for (own, parent, left, expected) in [
        ("drop-shadow(-100px 0 0 red)", "none", 0., true),
        ("drop-shadow(-100px 0 0 red)", "none", 45., false),
        ("none", "drop-shadow(-100px 0 0 red)", 0., true),
        ("none", "drop-shadow(-100px 0 0 red)", 45., false),
        ("drop-shadow(-100px 0 0 transparent)", "none", 0., false),
        ("blur(5px)", "none", 70., true),
        ("none", "blur(5px)", 70., true),
        ("none", "blur(5px)", 45., false),
    ] {
        let html = format!(r#"<section style="position:relative;width:160px;height:80px;filter:{parent}">
            <div data-sheet-three="invalid" style="position:absolute;left:100px;top:10px;width:20px;height:20px;filter:{own}"></div>
        </section>"#);
        let (doc, root) = legacy_three_doc(&html);
        let images = Images::default();
        let opts = CaptureOptions { root: Some(&root), width: 320., pixel_ratio: 1., format: ImageFormat::Png, images: &images };
        let request = PreviewOptions::new(1., None, Some([left, 0., 20., 80.])).expect("options");
        let shot = preview(doc, &opts, request).expect("capture");
        assert_eq!(shot.skipped_images.len(), usize::from(expected), "{own} / {parent} at {left}");
        assert_eq!(images.three.get().is_some(), expected, "cull before validation");
    }
}

#[test]
fn three_capture_blending_repaints_siblings_without_charging_their_layers_again() {
    let scene = include_str!("../../sheet-model/tests/fixtures/three.json");
    let layer = format!("<div data-sheet-three='{scene}' style='position:absolute;left:0;top:0;width:24px;height:24px'></div>");
    let html = format!("<section style='position:relative;width:80px;height:60px'>{}
        <div style='position:absolute;left:0;top:0;width:24px;height:24px'>
            <div style='width:24px;height:24px;background:red;mix-blend-mode:multiply'></div>
        </div>{layer}</section>", layer.repeat(8));
    let doc = Document::empty("blend", "Blending", 0.);
    let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = Arc::new(doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("insert").document);
    let images = Images::default();
    let opts = CaptureOptions { root: Some(&plan.roots[0]), width: 320., pixel_ratio: 1., format: ImageFormat::Png, images: &images };
    let shot = capture::preview(doc, &opts, capture::PreviewOptions::for_export()).expect("blend");
    assert!(shot.skipped_images.is_empty(), "{:?}", shot.skipped_images);
}

#[test]
fn three_plain_capture_marks_omitted_layers_without_a_gpu_warning() {
    let (doc, root) = legacy_three_doc("<div data-sheet-three='invalid' style='width:24px;height:24px'></div>");
    let images = Images::default();
    let opts = CaptureOptions { root: Some(&root), width: 320., pixel_ratio: 1., format: ImageFormat::Png, images: &images };
    let shot = capture::capture(doc, &opts).expect("plain capture");
    assert!(shot.approximate);
    assert!(!shot.gpu_limited);
}

#[test]
fn three_capture_budgets_still_pixels_even_on_cache_hits() {
    use crate::three::{CAPTURE_LIMIT, StillBudget};
    let data = include_str!("../../sheet-model/tests/fixtures/three.json");
    let images = Images::default();
    let budget = StillBudget::default();
    for id in ["a", "b", "c", "d", "e"] {
        let frame = budget.get(&images, id, data, [1600, 1000]).expect("fits");
        assert_eq!(frame.size(), (1600, 1000));
        assert_eq!(budget.get(&images, id, data, [1600, 1000]).expect("repaint").signature(), frame.signature());
    }
    assert_eq!(budget.get(&images, "f", "invalid", [1, 1]).err(), Some(CAPTURE_LIMIT), "before parsing");
    assert_eq!(budget.get(&images, "g", data, [1600, 1000]).err(), Some(CAPTURE_LIMIT));
    let first = budget.get(&images, "a", data, [1600, 1000]).expect("original");
    images.three.get().expect("cache").clear();
    assert_eq!(budget.get(&images, "a", data, [1600, 1000]).expect("after eviction").signature(), first.signature());
    assert!(StillBudget::default().get(&images, "g", data, [1600, 1000]).is_ok());
}

#[test]
fn three_overdraw_retries_before_caching_or_presenting_nearer_geometry() {
    use crate::three::{Renderer, StillBudget, Stills, View};
    use sheet_model::three::{Geometry, Scene};
    let fixture = include_str!("../../sheet-model/tests/fixtures/three.json");
    let mut scene = Scene::parse(fixture).expect("scene");
    let mut front = scene.objects.remove(0);
    for _ in 0..24 {
        let mut plane = Scene::parse(fixture).expect("plane").objects.remove(0);
        plane.mesh.as_mut().expect("material").geometry = Geometry::PlaneGeometry(20., 20., 1, 1);
        scene.objects.push(plane);
    }
    front.position[2] = 1.;
    front.mesh.as_mut().expect("front").color = 0x00ff00;
    scene.objects.push(front);
    let data = serde_json::to_string(&scene).expect("data");
    let images = Images::default();
    let cache = images.three.get_or_init(Stills::default);
    let still = || cache.get(&data, [256, 256]).expect("still");
    let pixels = still();
    assert_eq!(pixels.signature(), still().signature());
    let (w, h) = pixels.size();
    assert!(w < 256 && w == h, "expected a reduced render");
    let center = ((h / 2 * w + w / 2) * 4) as usize;
    let rgba = pixels.rgba();
    assert_eq!(&rgba[center..center + 4], &[0, 255, 0, 255]);
    assert_eq!(&rgba[..4], &[255, 102, 0, 255]);
    let live = rune::Pixels::new();
    Renderer::new(scene).present([256, 256], View::default(), &live);
    assert_eq!(live.size(), pixels.size());
    assert_eq!(live.rgba(), rgba);

    // Three requested frames exceed 4 MP together, but their reduced stills fit.
    let large = || cache.get(&data, [1600, 1000]).expect("large still");
    let first = large();
    assert!(first.size().0 < 1600);
    for background in [0x00ff00, 0xff0000] {
        let mut opaque = Scene::parse(&data).expect("opaque");
        opaque.background = Some(background);
        let painted = cache.get(&serde_json::to_string(&opaque).expect("scene"), [1600, 1000]).expect("still");
        assert_eq!(painted.size(), first.size());
    }
    assert_eq!(first.signature(), large().signature(), "reuse reduced still at its requested size");
    let budget = StillBudget::default();
    for id in ["a", "b", "c", "d", "e", "f"] {
        let frame = budget.get(&images, id, &data, [1600, 1000]).expect("reduced frames share the capture");
        assert_eq!(frame.signature(), first.signature());
    }

    let full = |w| cache.get(fixture, [w, 1000]).expect("full size");
    let oldest = full(1600);
    full(1500);
    full(1400);
    assert_ne!(oldest.signature(), full(1600).signature(), "evict when actual pixels exceed 4 MP");
}

#[test]
fn three_wireframes_clip_long_edges_before_sampling() {
    use sheet_model::three::{Geometry, Scene};
    let mut scene = Scene::parse(include_str!("../../sheet-model/tests/fixtures/three.json")).expect("scene");
    scene.objects[0].position = [0.; 3];
    let mesh = scene.objects[0].mesh.as_mut().expect("plane");
    mesh.geometry = Geometry::PlaneGeometry(100., 100., 1, 1);
    mesh.wireframe = true;
    let frame = crate::three::Renderer::new(scene).render([1000, 1000], Default::default());
    assert_eq!(frame.size(), (1000, 1000));
    for (y, row) in frame.rgba().chunks_exact(4000).enumerate() {
        assert!(row.chunks_exact(4).any(|pixel| pixel[3] == 255), "gap at row {y}");
    }
}

/// Percentages of the page are of the page as it is laid out, grown to its content, whether the
/// whole page is laid out or one frame of it.
#[test]
fn relaying_out_one_frame_places_it_in_the_page_its_siblings_grew() {
    for (vertical, top, height) in [
        ("top:50%;height:10%", 1500., 300.),
        ("top:calc(50% + 10px);height:calc(10% - 5px)", 1510., 295.),
        ("top:max(50%, 40px);height:min(10%, 900px)", 1500., 300.),
        ("bottom:min(1%, 90px);height:20px", 2950., 20.),
        ("top:0;min-height:calc(1% + 1px)", 0., 31.),
    ] {
        let base = Document::empty("d", "D", 0.0);
        let html = format!(r#"<div style="position:static;height:3000px"></div><div data-name="Frame" style="position:absolute;left:min(50%, 90px);width:clamp(40px, 25%, 200px);{vertical}"></div>"#);
        let plan = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let doc = base.apply(&sheet_model::Transaction::new("Fixture", plan.operations)).expect("insert").document;
        let frame = doc.roots.iter().find(|id| doc.layer_name(id) == "Frame").expect("frame");
        let rect = |l: &sheet_layout::Layout| l.boxes[l.by_node[frame]].rect;
        let (styled, layout) = lay_out(&doc, &None, no_images());
        assert_eq!(layout.size.1, 3000., "the page grew");
        assert_eq!(rect(&layout), [90., top, 200., height], "{vertical}");
        let (_, alone) = relayout_root(&doc, &None, no_images(), &styled, &layout, frame).expect("an anchored frame lays out alone");
        assert_eq!(rect(&alone), rect(&layout), "{vertical}");
    }
}

#[test]
fn a_gradient_with_math_stops_paints_them_where_they_resolve() {
    let Some(sheet_css::paint::Image::Linear { stops, .. }) = sheet_css::paint::parse_image("linear-gradient(90deg, #f00 min(50%, 20px), #00f max(50%, 20px))", &sheet_css::length::Units { em: 16., rem: 16., vw: 0., vh: 0. }) else { panic!("linear") };
    let ends = |line: f32| {
        let ramp = crate::css_geom::gradient_stops_exact(&stops, sheet_css::Rgba::BLACK, line, false, None);
        [ramp.first(), ramp.last()].map(|stop| stop.expect("a stop").0)
    };
    assert_eq!(ends(100.), [0.2, 0.5]);
    assert_eq!(ends(25.), [0.5, 0.8]);
}

/// The rect, the padding and the corners an inline element is painted with.
type InlinePart = ([f32; 4], [f32; 4], crate::css_geom::Radii);

/// The boxed inline elements of `body`, as they are painted.
fn inline_parts(body: &str) -> Vec<InlinePart> {
    let base = Document::empty("inline", "Inline", 0.0);
    let html = format!("<main style='position:absolute;left:0;top:0;font:16px/20px sans-serif'>{body}</main>");
    let plan = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = base.apply(&sheet_model::Transaction::new("Inline", plan.operations)).expect("insert").document;
    let (_, layout) = lay_out(&doc, &None, no_images());
    layout.boxes.iter().flat_map(|b| match &b.content {
        sheet_layout::Content::Text(run) => {
            let parts = crate::text_host::box_fragments(run, [b.rect[2], b.rect[3]]);
            parts.into_iter().map(|part| (part.rect, part.padding, part.corners)).collect()
        }
        _ => Vec::new(),
    }).collect()
}

#[test]
fn inline_padding_takes_percentages_of_the_block_around_it() {
    let badge = |width: &str, padding: &str| inline_parts(&format!("<div style='{width}'><span style='background:#f00;padding:{padding}'>Badge</span> and more</div>"));
    for (width, math, points) in [
        ("width:200px", "0 min(10%, 12px)", "0 12px"),
        ("width:60px", "0 min(10%, 12px)", "0 6px"),
        ("width:200px", "0 max(4px, 10%)", "0 20px"),
        ("width:200px", "0 calc(2px + 5%) 0 clamp(3px, 1%, 9px)", "0 12px 0 3px"),
        ("width:200px", "0 5%", "0 10px"),
        // Of the block's own width, not of the room its padding or the text's size leaves.
        ("box-sizing:border-box;width:240px;padding:0 20px", "0 10%", "0 20px"),
        ("width:200px;height:300px;writing-mode:vertical-rl", "0 min(10%, 60px)", "0 30px"),
    ] {
        let (math, points) = (badge(width, math), badge(width, points));
        assert!(!points.is_empty() && points[0].1.iter().any(|&side| side > 0.0), "{width}: {points:?}");
        assert_eq!(math, points, "{width}");
    }
}

#[test]
fn inline_corners_take_percentages_of_the_part_they_round() {
    let corners = |radius: &str| inline_parts(&format!("<div style='width:200px'><span style='background:#f00;padding:0 12px;border-radius:{radius}'>Badge</span></div>"));
    let parts = corners("min(50%, 8px)");
    assert_eq!(parts.iter().map(|part| part.2).collect::<Vec<_>>(), [[[8.0; 2]; 4]]);
    let half = corners("50%");
    let [_, _, w, h] = half[0].0;
    assert_eq!(half[0].2, [[w / 2.0, h / 2.0]; 4]);
}

#[test]
fn gradient_stops_and_tiles_count_ems_and_the_viewport() {
    use crate::paint::Layer;
    // The page is 1440 points wide, so 2.5vw is 36.
    let stop = |at: &str| match only_layer(&layers_of(&format!("font-size:24px;background-image:linear-gradient(90deg,#f00 {at},#00f {at})"), 80., 20.)) {
        Layer::Linear(_, stops, ..) => stops[0].0 * 80.0,
        other => panic!("{other:?}"),
    };
    assert_eq!([stop("clamp(10px, 50%, 2em)"), stop("min(80%, 2em)"), stop("2em"), stop("min(80%, 2.5vw)")], [40., 48., 48., 36.]);
    let tile = |size: &str| match only_layer(&layers_of(&format!("font-size:24px;background-image:linear-gradient(#f00,#00f);background-size:{size}"), 100., 100.)) {
        Layer::Linear(_, _, tile, _) => *tile,
        other => panic!("{other:?}"),
    };
    assert_eq!(tile("2em 1em"), Some((48., 24.)));
    assert_eq!(tile("min(2em, 90%) 2.5vw"), Some((48., 36.)));
    assert_eq!(tile("calc(1em + 10%) min(90%, 2.5vw)"), Some((34., 36.)));
}

#[test]
fn a_background_tile_that_math_leaves_no_room_for_paints_nothing() {
    for (size, repeat) in [("min(30px, 50% - 60px) 20px", "repeat"), ("min(30px, 50% - 60px) 20px", "no-repeat"), ("20px calc(10% - 40px)", "repeat-x"), ("calc(-1px) 20px", "repeat"), ("0 20px", "repeat")] {
        for image in ["linear-gradient(#f00,#00f)", "radial-gradient(#f00,#00f)", "conic-gradient(#f00,#00f)", "repeating-linear-gradient(#f00,#00f 4px)", "url(/api/asset/logo)"] {
            let layers = layers_of(&format!("background-image:{image};background-size:{size};background-repeat:{repeat}"), 100., 100.);
            assert!(layers.is_empty(), "{image} at {size}, {repeat}: {layers:?}");
        }
    }
    // A negative number of points is not a size, so what came before it holds.
    let kept = "background-image:linear-gradient(#f00,#00f)";
    for bad in ["-30px 20px", "20px -5%", "10px 10px 10px", "wide"] {
        let doc = Document::empty("bgs", "Backgrounds", 0.);
        let html = format!("<style>.tile{{{kept};background-size:30px 20px}}</style><div class='tile' style='width:100px;height:100px;background-size:{bad}'></div>");
        let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let doc = doc.apply(&sheet_model::Transaction::new("bgs", plan.operations)).expect("insert").document;
        let (styled, _) = lay_out(&doc, &None, no_images());
        let style = &styled.nodes[styled.by_id[&doc.visible_roots(&None)[0]]].style;
        assert!(matches!(only_layer(&painted(style, 100., 100., 0)), crate::paint::Layer::Linear(_, _, Some((30., 20.)), _)), "{bad}");
    }
}

/// The width of an inline element's padding comes from its block, also where the line has boxes
/// beside the text and where the block is only as wide as its content.
#[test]
fn a_line_is_as_long_as_the_inline_padding_painted_on_it() {
    let lay = |block: &str, body: &str| {
        let base = Document::empty("inline", "Inline", 0.0);
        let html = format!("<main style='position:absolute;left:0;top:0;width:900px;font:16px/20px sans-serif'><div style='position:absolute;{block}'>{body}</div></main>");
        let plan = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let doc = base.apply(&sheet_model::Transaction::new("Inline", plan.operations)).expect("insert").document;
        let (_, layout) = lay_out(&doc, &None, no_images());
        // Past the page and `main`.
        layout.boxes.iter().skip(2).map(|b| b.unrounded).collect::<Vec<_>>()
    };
    let icon = "<b style='display:inline-block;width:30px;height:10px'></b>";
    let badge = |padding: &str| format!("<span style='background:#f00;padding:{padding}'>Badge</span>");
    for (math, points) in [("0 min(10%, 12px)", "0 12px"), ("0 10%", "0 40px"), ("0 calc(2px + 1%) 0 max(3px, 5%)", "0 6px 0 20px")] {
        assert_eq!(lay("width:400px", &format!("{icon}{}", badge(math))), lay("width:400px", &format!("{icon}{}", badge(points))), "{math}");
        let nested = |padding: &str| format!("<i style='padding:{padding}'>One {}</i> more", badge(padding));
        assert_eq!(lay("width:400px", &nested(math)), lay("width:400px", &nested(points)), "nested {math}");
    }
    for body in [badge("0 calc(10px + 5%)"), format!("{icon}{} and words", badge("0 calc(10px + 5%)")), format!("Some <i style='padding:0 5%'>nested {}</i>", badge("0 min(5%, 9px)"))] {
        let hug = lay("", &body);
        assert_eq!(hug, lay(&format!("width:{}px", hug[0][2]), &body), "{body}");
    }
    let [hug, plain] = ["0 calc(10px + 5%)", "0"].map(|padding| lay("", &badge(padding))[0]);
    assert_eq!(hug[2], plain[2] + 20.0, "as wide as the text and the points");
}

fn import_markup(html: &str) -> Document {
    let doc = Document::empty("moni98", "MONI-98", 0.);
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    doc.apply(&sheet_model::Transaction::new("MONI-98", plan.operations)).expect("insert").document
}

fn shot_of(doc: &Document, width: f32) -> image::RgbaImage {
    let o = CaptureOptions { root: Some(&doc.roots[0]), width, pixel_ratio: 1.0, format: ImageFormat::Png, images: no_images() };
    decode(&capture(Arc::new(doc.clone()), &o).expect("capture"))
}

/// Declarations keep source order, so a later shorthand (`margin:0`) overrides an earlier
/// longhand (`margin-left:10px`). CSS Cascade 4 §6.4.2: later declarations win.
#[test]
fn moni98_declaration_order_shorthand_overrides_earlier_longhand() {
    let doc = import_markup(
        "<style>.m{margin-left:10px;margin:0}</style>\
         <div style='width:200px;height:80px;background:#fff'>\
         <div class='m' style='width:80px;height:40px;background:#f00'></div></div>",
    );
    let img = shot_of(&doc, 200.);
    let left = img.get_pixel(4, 20).0;
    assert!(left[0] > 200 && left[1] < 60 && left[2] < 60, "box starts at x=0 (got {left:?})");
}

/// Inline `style=""` declarations keep source order too.
#[test]
fn moni98_inline_declaration_order_shorthand_overrides_earlier_longhand() {
    let doc = import_markup(
        "<div style='width:200px;height:80px;background:#fff'>\
         <div style='width:80px;height:40px;background:#f00;margin-left:10px;margin:0'></div></div>",
    );
    let img = shot_of(&doc, 200.);
    let left = img.get_pixel(4, 20).0;
    assert!(left[0] > 200 && left[1] < 60 && left[2] < 60, "box starts at x=0 (got {left:?})");
}

#[test]
fn visibility_hidden_ancestor_keeps_visible_descendant() {
    let doc = import_markup(
        "<div style='width:200px;height:100px;background:#fff'>\
         <div style='visibility:hidden'>\
         <div style='width:80px;height:40px;background:#f00;visibility:visible'></div></div></div>",
    );
    let Some(shot) = capture_or_skip(doc, &CaptureOptions { width: 200., ..opts(None, 1.) }) else { return };
    let img = decode(&shot);
    let p = img.get_pixel(20, 20).0;
    assert!(p[0] > 200 && p[1] < 60 && p[2] < 60, "visible descendant paints red (got {p:?})");
}

#[test]
fn visibility_hidden_text_paints_nothing() {
    let doc = import_markup(
        "<div style='width:200px;height:60px;background:#fff'>\
         <span style='visibility:hidden;font:bold 24px sans-serif'>SECRET</span></div>",
    );
    let Some(shot) = capture_or_skip(doc, &CaptureOptions { width: 200., ..opts(None, 1.) }) else { return };
    let img = decode(&shot);
    let dark = img.pixels().filter(|p| p.0[..3].iter().all(|c| *c < 128)).count();
    assert_eq!(dark, 0, "hidden text paints nothing");
}

#[test]
fn visibility_hidden_container_paints_visible_inline_text() {
    let doc = import_markup(
        "<div style='width:200px;height:60px;background:#fff;visibility:hidden;font:bold 24px sans-serif'>\
         HIDDEN<span style='visibility:visible'>SHOWN</span></div>",
    );
    let Some(shot) = capture_or_skip(doc, &CaptureOptions { width: 200., ..opts(None, 1.) }) else { return };
    let img = decode(&shot);
    let dark = img.pixels().filter(|p| p.0[..3].iter().all(|c| *c < 128)).count();
    assert!(dark > 100, "visible inline text paints (got {dark} dark pixels)");
}

#[test]
fn visibility_hidden_container_keeps_visible_inline_box() {
    let doc = import_markup(
        "<div style='width:200px;height:60px;background:#fff;font:bold 24px sans-serif'>\
         <span style='visibility:hidden'>\
         <span style='visibility:visible;background:#f00;padding:0 20px'><span style='visibility:hidden'>X</span></span>\
         </span></div>",
    );
    let Some(shot) = capture_or_skip(doc, &CaptureOptions { width: 200., ..opts(None, 1.) }) else { return };
    let img = decode(&shot);
    let p = img.get_pixel(10, 10).0;
    assert!(p[0] > 200 && p[1] < 60 && p[2] < 60, "visible inline box paints red (got {p:?})");
}

#[test]
fn visibility_hidden_ancestor_suppresses_own_outline_and_border() {
    let doc = import_markup(
        "<div style='width:200px;height:120px;background:#fff'>\
         <div style='position:absolute;left:20px;top:20px;width:100px;height:60px;visibility:hidden;\
          outline:7px solid #00f;border:6px solid #f00;border-radius:50%'>\
         <div style='position:absolute;inset:10px;background:#0f0;visibility:visible'></div></div></div>",
    );
    let Some(shot) = capture_or_skip(doc, &CaptureOptions { width: 200., ..opts(None, 1.) }) else { return };
    let img = decode(&shot);
    let white = |p: [u8; 4]| p[..3].iter().all(|c| *c > 240);
    assert!(white(img.get_pixel(16, 50).0), "outline suppressed (got {:?})", img.get_pixel(16, 50).0);
    assert!(white(img.get_pixel(23, 50).0), "border suppressed (got {:?})", img.get_pixel(23, 50).0);
    let green = img.get_pixel(70, 50).0;
    assert!(green[1] > 200 && green[0] < 60 && green[2] < 60, "visible child paints green (got {green:?})");
}

#[test]
fn visibility_hidden_ancestor_does_not_render_its_three_scene() {
    let data = include_str!("../../sheet-model/tests/fixtures/three.json");
    let html = format!(
        "<div data-sheet-three='{data}' style='width:120px;height:90px;visibility:hidden'>\
         <div style='width:40px;height:40px;background:#f00;visibility:visible'></div></div>"
    );
    let base = Document::empty("hidden-three", "Hidden three", 0.);
    let plan = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = base.apply(&sheet_model::Transaction::new("Hidden three", plan.operations)).expect("insert").document;
    let images = Images::default();
    let shot = capture_or_skip(doc, &CaptureOptions { width: 120., pixel_ratio: 1., format: ImageFormat::Png, images: &images, root: None });
    if shot.is_none() { return; }
    assert!(images.three.get().is_none(), "hidden scene is not rendered");
}

#[test]
fn visibility_hidden_paragraph_underline_covers_visible_span() {
    let doc = import_markup(
        "<div style='visibility:hidden;text-decoration:underline;font:16px/20px Inter'>\
         <span style='visibility:visible'>shown</span></div>",
    );
    let (_, layout) = lay_out(&doc, &None, no_images());
    let run = layout.boxes.iter().find_map(|b| match &b.content { sheet_layout::Content::Text(run) => Some(run), _ => None }).expect("text");
    let spans = crate::text_host::spans(run);
    assert!(spans.iter().any(|s| s.underline.is_some()), "visible span inherits the paragraph underline: {spans:?}");
}

#[test]
fn visibility_hidden_text_is_not_filled_by_background_clip() {
    let doc = import_markup(
        "<div style='width:200px;height:60px;background:#fff'>\
         <div style='width:200px;height:60px;color:transparent;background:#f00;background-clip:text;font:bold 24px sans-serif'>\
         <span style='visibility:hidden'>SECRET</span></div></div>",
    );
    let Some(shot) = capture_or_skip(doc, &CaptureOptions { width: 200., ..opts(None, 1.) }) else { return };
    let img = decode(&shot);
    let red = img.pixels().filter(|p| p.0[0] > 200 && p.0[1] < 60 && p.0[2] < 60).count();
    assert_eq!(red, 0, "hidden glyphs get no background fill");
}

#[test]
fn visibility_flattened_inline_box_keeps_background_owner_visibility() {
    let doc = import_markup(
        "<div style='width:200px;height:60px;background:#fff;font:bold 24px sans-serif'>\
         <span style='background:#f00;padding:4px'><span style='visibility:hidden;padding:4px'>X</span></span></div>",
    );
    let Some(shot) = capture_or_skip(doc, &CaptureOptions { width: 200., ..opts(None, 1.) }) else { return };
    let img = decode(&shot);
    let red = img.pixels().filter(|p| p.0[0] > 200 && p.0[1] < 60 && p.0[2] < 60).count();
    assert!(red > 10, "visible background paints around the hidden inner box");
}

fn visibility_run(html: &str) -> sheet_layout::TextRun {
    let (_, layout) = lay_out(&import_markup(html), &None, no_images());
    layout.boxes.iter().find_map(|b| match &b.content {
        sheet_layout::Content::Text(run) => Some((**run).clone()),
        _ => None,
    }).expect("text")
}

#[test]
fn visibility_masks_keep_font_metrics_and_intersect_selected_bytes() {
    let capture = |body: &str| {
        let doc = import_markup(&format!("<div style='width:320px;height:80px;background:white'>{body}</div>"));
        let shot = capture_or_skip(doc, &CaptureOptions { width: 320., ..opts(None, 1.) })?;
        Some(decode(&shot))
    };
    let big = "<span style='font-size:48px;font-weight:700;font-style:italic'>BIG</span>";
    let Some(plain) = capture(&format!("<div style='font:16px/64px Inter;color:red'>{big}</div>")) else { return };
    let Some(mask) = capture(&format!(
        "<div style='font:16px/64px Inter;color:transparent;background:red;background-clip:text'>{big}<span style='visibility:hidden'>SECRET</span></div>",
    )) else { return };
    let red = |img: &image::RgbaImage| img.pixels().filter(|p| p[0] > 200 && p[1] < 100 && p[2] < 100).count();
    let (a, b) = (red(&plain), red(&mask));
    assert!(a > 100 && a.abs_diff(b) < a / 5, "glyph geometry changed from {a} to {b} red pixels");

    let Some(stroke) = capture(
        "<div style='visibility:hidden;font:40px/60px monospace;color:transparent'>\
         <span style='visibility:visible;-webkit-text-stroke:3px red'>A</span>xxxxxx<span style='visibility:visible'>B</span></div>",
    ) else { return };
    assert!(red(&stroke) > 10, "the selected A must have an outline");
    assert_eq!(red(&image::imageops::crop_imm(&stroke, 100, 0, 220, 80).to_image()), 0, "B must have no outline");
}

#[test]
fn visibility_paragraph_decorations_follow_visible_text_only() {
    use rune::text::DecorationLine;
    for (base, span, expected) in [
        ("hidden", "visible", vec![2..5]),
        ("visible", "hidden", vec![0..2, 5..7]),
    ] {
        let run = visibility_run(&format!(
            "<div style='visibility:{base};text-decoration:underline line-through'>aa<span style='visibility:{span}'>bbb</span>cc</div>",
        ));
        let lines = crate::text_host::decorations(&run, 400., None);
        for kind in [DecorationLine::Underline, DecorationLine::Strikethrough] {
            let ranges: Vec<_> = lines.iter().filter(|line| line.decoration_line() == kind).map(|line| line.range()).collect();
            assert_eq!(ranges, expected, "{base} paragraph, {kind:?}");
        }
    }
}

#[test]
fn visibility_lod_keeps_only_the_visible_descendants() {
    let doc = import_markup(
        "<main style='width:400px;height:300px;visibility:hidden;background:red;outline:6px solid red;box-shadow:0 0 3px red'>\
         <div style='width:200px;height:100px;visibility:visible;background:#00ff00'></div>\
         <div style='width:200px;height:100px;opacity:0'><div style='width:200px;height:100px;visibility:visible;background:red'></div></div>\
         <div style='font-size:16px;color:red'>secret</div></main>",
    );
    let (styled, layout) = lay_out(&doc, &None, no_images());
    let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, media: &NoMedia, images: no_images(), skip: None, scale: 1. };
    let root = paint.roots()[0];
    let lod = |i| paint.boxed_lod(i, [0.; 2], 0.2, &|_| None, &|_, _, _, e| e);
    assert!(lod(layout.boxes[root].children[1]).is_none(), "opacity zero prunes the subtree");
    assert!(lod(layout.boxes[root].children[2]).is_none(), "no hint for hidden text");
    let mut rt = rune::Runtime::new(lod(root).expect("visible descendant"), |el, _| el.clone(), (400., 300.), rune::Env::default());
    rt.frame(0.);
    let elements = rt.elements();
    assert!(elements.iter().any(|e| e.fill == rune::Color::srgb(0x00ff00)));
    assert!(!elements.iter().any(|e| e.fill.r > 0.9 && e.fill.a > 0.));
}

#[test]
fn visibility_hidden_groups_clip_at_the_padding_edge_and_do_not_supply_backdrops() {
    let Some(at) = tiles_or_skip(&[
        "<div style='position:absolute;inset:0;visibility:hidden;overflow:hidden;border:6px double red'>\
         <div style='position:absolute;inset:-6px;background:blue;visibility:visible'></div></div>",
        "<div style='width:40px;height:40px;visibility:hidden;background:red'>\
         <div style='width:40px;height:40px;background:white;visibility:visible;mix-blend-mode:difference'></div></div>",
        "<div style='width:40px;height:40px;visibility:hidden;background:linear-gradient(red, red)'>\
         <div style='width:40px;height:40px;background:white;visibility:visible;mix-blend-mode:difference'></div></div>",
    ]) else { return };
    assert!(near(&at(0, 3, 20), [255; 3]), "no child or border ink outside the padding edge: {:?}", at(0, 3, 20));
    assert!(near(&at(0, 9, 20), [0, 0, 255]), "child inside the padding edge: {:?}", at(0, 9, 20));
    for tile in [1, 2] {
        assert!(near(&at(tile, 20, 20), [0; 3]), "white over white with difference: {:?}", at(tile, 20, 20));
    }
}

#[test]
fn visibility_svg_keeps_visible_letters_in_place_and_omits_hidden_ink() {
    use crate::vector::{SvgOptions, svg_with};
    let doc = Arc::new(import_markup(
        "<main style='width:400px;height:120px;color:#1144aa'>first<span style='visibility:hidden;color:red'>SECRET</span>last\
         <div style='visibility:hidden;background:red;transform:translateX(10px)'>HIDDEN<span style='visibility:visible;color:#008800'>SHOWN</span></div></main>",
    ));
    let root = &doc.roots[0];
    let group = doc.index().children(root).last().expect("group").clone();
    for outline_text in [false, true] {
        let export = |id: &str| svg_with(doc.clone(), &opts(Some(id), 1.), &SvgOptions { outline_text, ..Default::default() }).expect("export").svg;
        let svg = export(root);
        assert!(svg.contains("#1144aa") && svg.contains("#008800") && !svg.contains("#ff0000"), "unexpected paint in {svg}");
        assert!(!svg.contains("SECRET") && !svg.contains("HIDDEN"));
        if !outline_text {
            assert!(svg.contains("first") && svg.contains("last") && svg.contains("SHOWN"), "{svg}");
            assert!(svg.contains("<tspan x="), "text following the gap must be positioned: {svg}");
        }
        let one = export(&group);
        assert!(one.contains("#008800") && !one.contains("#ff0000"), "selecting the hidden group: {one}");
    }
}

#[test]
fn visibility_three_capture_respects_the_layer_and_ancestor_clip_and_opacity() {
    let data = include_str!("../../sheet-model/tests/fixtures/three.json");
    for (extra, shown) in [("", true), ("opacity:0", false), ("height:1px;overflow:hidden;padding:0", false)] {
        let html = format!(
            "<div style='visibility:hidden;position:relative;width:120px;height:90px;{extra}'>\
             <div data-sheet-three='{data}' style='position:absolute;top:10px;width:80px;height:60px;visibility:visible'></div></div>",
        );
        let images = Images::default();
        let Some(_) = capture_or_skip(import_markup(&html), &CaptureOptions { images: &images, ..opts(None, 1.) }) else { return };
        assert_eq!(images.three.get().is_some(), shown, "raster, {extra}");
        assert_eq!(svg_of(&html).contains("data:image/png;base64,"), shown, "SVG, {extra}");
    }
}

#[test]
fn parallel_boards_share_identity_maps_and_changes_keep_the_right_root() {
    use sheet_model::frames::{FrameSpec, frame_node};
    let mut doc = Document::empty("boards", "Boards", 0.);
    for i in 0..512 {
        let board = frame_node(FrameSpec {
            name: "Card", parent: None, order: i as f64, width: 120., height: 75.,
            left: (i % 40 * 150) as f64, top: (i / 40 * 95) as f64,
        });
        doc.roots.push(board.id().to_owned());
        doc.nodes.insert(board.id().to_owned(), board);
    }
    let images = Images::default();
    let (styled, layout) = lay_out(&doc, &None, &images);
    assert!(Arc::ptr_eq(&styled.by_id, &layout.by_node));
    for (i, id) in doc.roots.iter().enumerate() {
        assert_eq!(styled.by_id[id], i + 1);
        assert_eq!(layout.boxes[layout.by_node[id]].rect[0], (i % 40 * 150) as f32);
    }
    let last = doc.roots.last().expect("last board").clone();
    let mut after = doc.clone();
    let Some(Node::Element(node)) = after.nodes.get_mut(&last) else { panic!("last frame") };
    node.styles.insert("width".into(), "143px".into());
    assert_eq!(changed_frames(&doc, &after, &None, &layout), Some(vec![last.clone()]));
    let (next, moved) = relayout_root(&after, &None, &images, &styled, &layout, &last).expect("splice");
    assert_eq!(moved.boxes[next.by_id[&last]].rect[2], 143.);
    assert_eq!(layout.boxes[layout.by_node[&last]].rect[2], 120.);
    after.metadata.layer_states.entry(doc.roots[1].clone()).or_default().hidden = true;
    assert!(changed_frames(&doc, &after, &None, &layout).is_none(), "a hidden sibling needs the full page");
}

#[test]
fn overline_paints_a_line_above_the_letters() {
    let tile = |css: &str| format!("<p style='margin:0;width:40px;height:40px;font:900 28px/40px Inter;color:#000;{css}'>H</p>");
    let tiles = [tile(""), tile("text-decoration:overline")];
    let Some(at) = tiles_or_skip(&tiles.iter().map(String::as_str).collect::<Vec<_>>()) else { return };
    let dark = |tile: usize, y: u32| (0..40).filter(|&x| at(tile, x, y).0[0] < 128).count();
    let changed: usize = (0..40).map(|y| dark(1, y).saturating_sub(dark(0, y))).sum();
    assert!(changed >= 20, "overline draws a line above the letters: {changed} extra dark pixels");
    let rows: Vec<_> = (0..12).map(|y| dark(1, y).saturating_sub(dark(0, y))).collect();
    assert!(rows.iter().max().is_some_and(|&n| n >= 8), "the line spans the word: {rows:?}");
}

#[test]
fn svg_overline_paints_before_glyphs_and_line_through_after() {
    let doc = Document::empty("d", "OverlineSvg", 0.);
    let html = "<p style='margin:0;width:120px;height:60px;font:40px/40px Inter;color:#ff0000;text-decoration:overline line-through #0000ff 4px'>H</p>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let page = doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
    let svg = crate::vector::svg(Arc::new(page), &opts(Some(&plan.roots[0]), 1.)).expect("svg").svg;
    let text_at = svg.find("<text").or_else(|| svg.find("<path")).expect("glyphs");
    let first_deco = svg.find(r##"fill="#0000ff""##).expect("overline");
    let last_deco = svg.rfind(r##"fill="#0000ff""##).expect("line-through");
    assert!(first_deco < text_at, "overline must paint before glyphs: {svg}");
    assert!(last_deco > text_at, "line-through must paint after glyphs: {svg}");
}

#[test]
fn layer_noise_and_colour_overlay_preserve_the_silhouette() {
    let shot = |css: &str| {
        let doc = Document::empty("d", "Effects", 0.);
        let html = format!("<div style='width:80px;height:80px;border-radius:28px;background:#0000ff;-sheet-effects:{css}'></div>");
        let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("import");
        let page = doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
        capture_or_skip(page, &opts(Some(&plan.roots[0]), 1.)).map(|c| decode(&c))
    };
    let Some(tinted) = shot("color-overlay(#ff0000)") else { return };
    assert!(near(tinted.get_pixel(40,40), [255,0,0]));
    assert_eq!(tinted.get_pixel(0,0)[3], 0);
    let noise = shot("noise(100% 1px)").expect("noise");
    let values = (20..60).map(|x| noise.get_pixel(x, 40)[0]).collect::<std::collections::HashSet<_>>();
    assert!(values.len() > 10);
    assert_eq!(noise.get_pixel(0,0)[3], 0);
}

#[test]
fn svg_effect_chain_matches_canvas_ordering() {
    let export = |style: &str| {
        let doc = Document::empty("d", "Effects", 0.);
        let html = format!("<div style='width:80px;height:80px;background:#0000ff;{style}'></div>");
        let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("import");
        let page = doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
        crate::vector::svg(Arc::new(page), &opts(Some(&plan.roots[0]), 1.)).expect("svg").svg
    };
    let overlay_shadow = export("filter:drop-shadow(40px 0 0 #000);-sheet-effects:color-overlay(#ff0000)");
    let matrix_at = overlay_shadow.find("<feColorMatrix").expect("overlay matrix");
    let offset_at = overlay_shadow.find("<feOffset").expect("drop-shadow offset");
    assert!(matrix_at < offset_at, "overlay must precede drop-shadow in SVG: {overlay_shadow}");

    let blur_noise = export("-sheet-effects:blur(12px) noise(100% 1px)");
    let noise_at = blur_noise.find("<feTurbulence").expect("noise");
    let blur_at = blur_noise.find("<feGaussianBlur").expect("blur");
    assert!(noise_at < blur_at, "noise must precede blur in SVG: {blur_noise}");
}
