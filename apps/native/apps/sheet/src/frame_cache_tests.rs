use super::*;
use sheet_model::{Transaction, html::Target};

#[test]
fn cached_frames_do_not_isolate_backdrop_filters_or_sharp_lenses() {
    use rune::el;

    let cached = |e| cache_if_independent(e).vis_flags.cache();
    assert!(cached(el().child(el().blur(4.))));
    assert!(cached(el().child(el().effect(1))));
    assert!(!cached(el().backdrop_blur(12.)));
    assert!(!cached(el().child(el().child(el().backdrop_blur(4.)))));
    assert!(!cached(el().child(el().effect(1).effect_backdrop(true))));
}

fn frame(root_style: &str, content: &str) -> (Document, StyledTree, Layout) {
    let html = format!("<main style='width:360px;height:230px;overflow:hidden;{root_style}'>{content}</main>");
    let empty = Document::empty("frame-cache", "Frame Cache", 0.0);
    let plan = empty.import_html(&html, Target::Append { parent: None }).unwrap();
    let doc = empty.apply(&Transaction::new("Frame", plan.operations)).unwrap().document;
    let (styled, layout) = sheet_render::lay_out(&doc, &None, &Images::default());
    (doc, styled, layout)
}

#[test]
fn only_moving_shader_layers_keep_the_canvas_frame_live() {
    for (content, live) in [
        ("", false),
        (r#"<div data-shader="not-a-shader"></div>"#, false),
        (r#"<div data-shader="water" data-shader-params='{"speed":0}'></div>"#, false),
        (r#"<div><div data-shader="water" data-shader-params='{"speed":2}'></div></div>"#, true),
    ] {
        let (doc, styled, layout) = frame("", content);
        let images = Images::default();
        let paint = Paint {
            blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, images: &images,
            media: &sheet_render::Frames::default(), skip: None, scale: 1.0,
        };
        assert_eq!(holds_live_shader(&paint, layout.boxes[0].children[0]), live, "{content}");
    }
}

fn fixture(root_style: &str, content: &str, media: bool) -> bool {
    let (doc, styled, layout) = frame(root_style, content);
    let images = Images::default();
    let root = layout.boxes[0].children[0];
    let mut frames = sheet_render::Frames::default();
    if media {
        let node = &styled.nodes[layout.boxes[layout.boxes[root].children[0]].styled];
        frames.nodes.insert(node.node_id().unwrap().to_owned(), Pixels::new());
    }
    let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, images: &images, media: &frames, skip: None, scale: 1.0 };
    eligible(&paint, root)
}

#[test]
fn design_materials_keep_frames_live_even_with_an_opaque_ground() {
    let panel = "<aside style='margin:40px;width:220px;height:120px;backdrop-filter:blur(8px)'></aside>";
    assert!(fixture("background:white", panel, false));
    for kind in sheet_model::material::Kind::ALL {
        let glass = panel.replace("margin:", &format!("-sheet-material:{};margin:", kind.name()));
        assert!(!fixture("background:white", &glass, false));
        assert!(!fixture(&format!("background:white;-sheet-material:{}", kind.name()), panel, false));
    }
}

#[test]
fn backdrop_requires_an_opaque_clipped_root() {
    let glass = "<aside style='margin:16px;width:305px;height:172px;backdrop-filter:blur(16px)'>Glass</aside>";
    assert!(fixture("background:#d8e4f8", glass, false));
    assert!(!fixture("background:#d8e4f880", glass, false));
    assert!(!fixture("background:#d8e4f8;overflow:visible", glass, false));
    assert!(!fixture("background:#d8e4f8;backdrop-filter:blur(16px)", "", false));
}

#[test]
fn a_background_that_ends_inside_the_frame_is_no_opaque_backdrop() {
    let glass = "<aside style='margin:16px;width:305px;height:172px;backdrop-filter:blur(16px)'>Glass</aside>";
    let cached = |css: &str| fixture(css, glass, false);
    // Frames behind this one show through what its color leaves clear.
    assert!(cached("padding:24px;background:white"));
    assert!(!cached("padding:24px;background:white content-box"));
    assert!(!cached("padding:0 0 1px;background:white content-box"));
    assert!(!cached("padding:10%;background:white content-box"), "padding of a percentage counts too");
    assert!(!cached("border:4px dashed black;background:white content-box"));
    assert!(!cached("border:4px dashed black;background:white padding-box"));
    assert!(!cached("border:4px solid #0008;background:white padding-box"));
    assert!(!cached("background:white text"));
    assert!(!cached("padding:24px;background:linear-gradient(red,blue), white content-box"), "the color ends where the lowest layer does");
    // Nothing of these is clear.
    assert!(cached("background:white content-box"));
    assert!(cached("padding:24px;background:white padding-box"));
    assert!(cached("border:4px dashed black;padding:24px;background:white"));
    assert!(cached("border:4px solid black;background:white padding-box"));
    assert!(cached("padding:24px;background:linear-gradient(red,blue) content-box, white"));
    assert!(cached("padding:24px;background:linear-gradient(red,blue) text, white"));
}

#[test]
fn backdrop_must_be_inset_from_every_frame_edge() {
    let inset = |left, top, right, bottom| {
        let glass = format!("<aside style='position:absolute;left:{left}px;top:{top}px;right:{right}px;bottom:{bottom}px;backdrop-filter:blur(16px)'>Glass</aside>");
        fixture("position:relative;background:#d8e4f8", &glass, false)
    };
    assert!(inset(16, 16, 16, 16));
    assert!(inset(24, 35, 31, 23));
    assert!(!inset(0, 16, 16, 16));
    assert!(!inset(16, 15, 16, 16));
    assert!(!inset(16, 16, 15, 16));
    assert!(!inset(16, 16, 16, 15));
}

#[test]
fn backdrop_moved_by_a_transform_stays_live() {
    let glass = |wrapper, own| {
        let content = format!("<div style='{wrapper}'><aside style='margin:16px;width:305px;height:172px;backdrop-filter:blur(16px);{own}'>Glass</aside></div>");
        fixture("background:#d8e4f8", &content, false)
    };
    assert!(glass("", ""));
    assert!(!glass("", "transform:translateX(-16px)"));
    assert!(!glass("transform:translateX(-16px)", ""));
    let beside = "<aside style='margin:16px;width:305px;height:120px;backdrop-filter:blur(16px)'>Glass</aside><p style='transform:rotate(2deg)'>Tilted</p>";
    assert!(fixture("background:#d8e4f8", beside, false));
}

#[test]
fn glass_that_picks_up_a_frame_beside_it_stays_live() {
    let glass = "<main style='position:absolute;left:400px;top:0;width:360px;height:230px;overflow:hidden;background:#d8e4f8'>\
        <aside style='position:absolute;left:24px;top:35px;width:305px;height:172px;backdrop-filter:blur(16px)'>Glass</aside></main>";
    let beside = |left, top| format!("<section style='position:absolute;left:{left}px;top:{top}px;width:360px;height:230px;background:#111'></section>");
    let cached = |html: String, n: usize| {
        let empty = Document::empty("beside", "Beside", 0.0);
        let plan = empty.import_html(&html, Target::Append { parent: None }).unwrap();
        let doc = empty.apply(&Transaction::new("Frames", plan.operations)).unwrap().document;
        let images = Images::default();
        let (styled, layout) = sheet_render::lay_out(&doc, &None, &images);
        let frames = sheet_render::Frames::default();
        let paint = Paint { blur_allowed: true, doc: &doc, styled: &styled, layout: &layout, images: &images, media: &frames, skip: None, scale: 1.0 };
        eligible(&paint, layout.boxes[0].children[n])
    };
    assert!(cached(format!("{}{glass}", beside(20, 0)), 1), "a 20px gap is out of its sight");
    assert!(!cached(format!("{}{glass}", beside(40, 0)), 1), "a frame touching it shows through the glass");
    assert!(!cached(format!("{}{glass}", beside(400, 0)), 1), "so does one underneath");
    assert!(cached(format!("{glass}{}", beside(40, 0)), 0), "a frame painted later is not behind the glass");
}

#[test]
fn layers_that_blend_with_the_canvas_stay_live() {
    let glass = "<aside style='margin:16px;width:305px;height:172px;backdrop-filter:blur(16px)'>Glass</aside>";
    assert!(!fixture("background:#d8e4f8;mix-blend-mode:multiply", glass, false));
    assert!(!fixture("background:#d8e4f8;mix-blend-mode:hue", glass, false));
    let blended = "<p style='filter:blur(4px)'>Blurred</p><img src='asset://art' width='120' height='80' style='mix-blend-mode:multiply'>";
    assert!(!fixture("", blended, false));
    assert!(fixture("background:#d8e4f8", blended, false));
}

#[test]
fn frame_text_reads_every_visible_word_in_order() {
    let read = |content| {
        let (_, styled, layout) = frame("", content);
        frame_text(&styled, &layout, layout.boxes[0].children[0])
    };
    assert_eq!(read("<h2>Title</h2><div><p>First</p><p>Second <b>bold</b></p></div>"), "Title\nFirst\nSecond bold");
    assert_eq!(read("<p style='width:40px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis'>Words the box cuts off</p>"), "Words the box cuts off");
    assert_eq!(read("<p>Shown</p><p style='visibility:hidden'>Hidden</p><div style='opacity:0'><p>Clear</p></div><p style='display:none'>Gone</p>"), "Shown");
    assert_eq!(read("<img src='asset://art' width='120' height='80'>"), "");
}

#[test]
fn foreground_blur_requires_an_image_and_excludes_live_media() {
    let blur = "<p style='filter:blur(4px)'>Blurred label</p>";
    let image = "<img src='asset://art' width='120' height='80'>";
    assert!(!fixture("", "", false));
    assert!(!fixture("", blur, false));
    assert!(!fixture("", image, false));
    assert!(fixture("", &format!("{blur}{image}"), false));
    assert!(!fixture("", &format!("{blur}{image}"), true));
}

#[test]
fn raster_limits_use_rounded_up_device_dimensions() {
    let size = |w, h, scale| raster_size([0.0, 0.0, w, h], scale);
    assert_eq!(size(1024.0, 1024.0, 2.0), Some(4_194_304));
    assert_eq!(size(1024.1, 1024.0, 2.0), None);
    assert_eq!(size(4096.0, 1.0, 1.0), Some(4096));
    assert_eq!(size(4096.1, 1.0, 1.0), None);
    assert_eq!(size(0.0, 1.0, 1.0), None);
    assert_eq!(size(f32::NAN, 1.0, 1.0), None);
}

#[test]
fn zoom_tiers_stay_stable_across_small_pinches() {
    for (zoom, tier) in [(0.1, 0.5), (0.625, 0.5), (0.626, 1.0), (1.0, 1.0), (1.25, 1.0),
                         (1.251, 2.0), (2.5, 2.0), (2.501, 4.0), (5.0, 4.0)] {
        assert_eq!(zoom_tier(zoom), Some(tier));
    }
    assert_eq!(zoom_tier(5.001), None, "a closer look draws live");
    assert_eq!(zoom_tier(crate::editor::MAX_ZOOM), None);
}

fn frame_key(frame_gen: u64) -> FrameKey {
    FrameKey { design: "design".into(), page: None, frame: "root/frame".into(), canvas_gen: 2, frame_gen, dark: false, stage: Color::WHITE }
}

#[test]
fn a_frame_queues_one_raster_and_a_new_one_replaces_its_old_versions() {
    let (jobs, queue) = mpsc::sync_channel(QUEUE_LIMIT);
    let (done, results) = mpsc::sync_channel(4);
    let mut cache = FrameCache::default();
    cache.connect(Arc::new(|| {}));
    cache.state.get_mut().worker = Some(Worker { jobs, results });
    let request = |cache: &FrameCache, key: FrameKey| cache.request(key, 1.0, 0, || {
        let (doc, styled, layout) = frame("", "");
        Source { doc: Arc::new(doc), styled: Arc::new(styled), layout: Arc::new(layout), images: Images::default() }
    });
    let finish = |job: Job| done.send((job.key, Some(Pixels::from_rgba(1, 1, vec![0; 4])))).unwrap();
    for frame_gen in 1..=5 {
        request(&cache, frame_key(frame_gen));
    }
    request(&cache, FrameKey { frame: "root/other".into(), ..frame_key(1) });
    let queued: Vec<Job> = queue.try_iter().collect();
    assert_eq!(queued.iter().map(|job| (job.key.frame.frame.as_str(), job.key.frame.frame_gen)).collect::<Vec<_>>(), [("root/frame", 1), ("root/other", 1)]);
    queued.into_iter().for_each(finish);
    assert!(cache.poll());
    request(&cache, frame_key(5));
    finish(queue.try_recv().unwrap());
    assert!(cache.poll());
    assert!(cache.get(&frame_key(1), 1.0).is_none());
    assert!(cache.get(&frame_key(5), 1.0).is_some());
    assert_eq!((cache.state.get_mut().rasters.len(), cache.state.get_mut().pixels), (2, 2));
}

#[test]
fn raster_lookup_prefers_the_exact_tier_and_never_uses_stale_content() {
    let cache = FrameCache::default();
    let frame = frame_key(3);
    assert!(cache.get(&frame, 2.0).is_none());
    let pixels = |side: u32| Some(Pixels::from_rgba(side, 1, vec![0; side as usize * 4]));
    let insert = |scale: f32, pixels| {
        cache.state.borrow_mut().rasters.push_back((Key { frame: frame.clone(), scale: scale.to_bits() }, pixels));
    };
    insert(1.0, pixels(1));
    assert_eq!(cache.get(&frame, 2.0).unwrap().size(), (1, 1));
    insert(2.0, None);
    assert!(cache.get(&frame, 2.0).is_none(), "a tier that failed draws live, not from a coarser one");
    insert(4.0, pixels(4));
    assert_eq!(cache.get(&frame, 1.0).unwrap().size(), (1, 1));
    assert!(cache.get(&FrameKey { frame_gen: 4, ..frame }, 1.0).is_none());
}

#[test]
fn a_rastered_frame_keeps_its_words_for_screen_readers() {
    let (done, arrived) = std::sync::mpsc::channel();
    let mut app = crate::App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.frame_cache.connect(Arc::new(move || { let _ = done.send(()); }));
        assert!(ed.paste_html(db, "<main style='position:absolute;left:0;top:0;width:360px;height:230px;overflow:hidden;background:#d8e4f8'>\
            <aside style='position:absolute;left:24px;top:35px;width:300px;height:160px;backdrop-filter:blur(16px)'>Glass words</aside></main>"));
        // Off macOS the layers panel starts open, and its row has the same words.
        ed.left_open = false;
        ed.select(None);
        ed.fitted = true;
        ed.set_camera([80., 100.], 1.0);
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1180., 800.), rune::Env::default());
    rt.frame(0.0);
    let words = |rt: &rune::Runtime<crate::App>| {
        let elements = rt.elements();
        (elements.iter().any(|e| e.text.as_deref() == Some("Glass words")), elements.iter().any(|e| e.label.as_deref() == Some("Glass words")))
    };
    assert_eq!(words(&rt), (true, false), "the frame draws live first");
    // Software Vulkan on headless runners can take several seconds under parallel tests;
    // wait on the worker's wake callback instead of polling against a short fixed loop.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut tick = 1;
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        if arrived.recv_timeout(left).is_err() { break; }
        let mut ready = false;
        rt.update(|app, _| ready = app.editor_mut().is_some_and(|ed| ed.frame_cache.poll()));
        rt.frame(f64::from(tick) * 0.02);
        tick += 1;
        if ready { break; }
    }
    if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() && words(&rt).0 { return; }
    assert_eq!(words(&rt), (false, true), "the raster reads as the text it replaced");
}
