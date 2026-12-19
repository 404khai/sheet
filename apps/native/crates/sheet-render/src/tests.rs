use std::sync::Arc;

use super::*;

fn doc() -> Document {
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
        let hits = text_host::review_text_hits(run, rect[2], [0., 5.], [rect[2], rect[3] - 5.]).expect("hits");
        assert_eq!(hits, [0, run.text.len()], "{label}");
        let boxes = text_host::review_text_boxes(run, rect[2], 0, run.text.len());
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
    assert_eq!(custom.align, sheet_css::style::TextAlign::Start);
    assert!((rect[1] - layout.boxes[layout.by_node[&doc.roots[2]]].rect[1]).abs() <= 1.0);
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
    assert!(near(image.get_pixel(10, 10), [255, 0, 0]), "the untransformed child is gone");
    assert!(near(image.get_pixel(65, 30), [0, 0, 255]), "the transformed child paints at its new location");

    let selection = opts(Some("b"), 1.0);
    let svg = crate::vector::svg(Arc::new(d.clone()), &selection).expect("SVG selection");
    assert_eq!((svg.width, svg.height), (60.0, 40.0));
    let Some(capture) = capture_or_skip(d, &selection) else { return };
    assert_eq!((capture.width, capture.height), (60, 40));
    assert!(near(decode(&capture).get_pixel(30, 20), [0, 0, 255]));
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
