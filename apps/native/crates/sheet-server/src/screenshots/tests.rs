use super::*;
use sheet_model::{Transaction, html::Target};
use sheet_render::capture::SkippedImage;

fn sample(html: &str) -> (Arc<Document>, String) {
    let doc = Document::empty("d", "Preview", 0.);
    let plan = doc.import_html(html, Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&Transaction::new("Fixture", plan.operations)).expect("apply").document;
    (Arc::new(doc), plan.roots[0].clone())
}

#[test]
fn deck_budget_counts_repeated_images_and_the_final_pdf_structure() {
    let db = Db::in_memory().unwrap();
    let (doc, id) = sample("<div style='width:80px;height:40px;background:red'></div><div style='width:8200px;height:1px'></div>");
    let view = View::from_args(&json!({"rootId":id}));
    let render = |roots: Value, inline, limit| {
        view.pdf_pages_with_limits(&db, doc.clone(), &roots, inline, 64_000_000, limit, &mut json!({})).map_err(|e| e.0)
    };
    assert!(render(json!([null]), true, usize::MAX).unwrap_err().contains("8192"));
    let roots = json!([id, id]);
    let pdf = render(roots.clone(), true, usize::MAX).unwrap();
    let jpeg = preview(doc.clone(), &view.options(ImageFormat::Jpeg, &design_images(&db, &doc)), PreviewOptions::for_pdf()).unwrap();
    let image_size = jpeg.image.bytes.len();
    for (inline, message) in [(true, "8 MiB inline"), (false, "64 MiB")] {
        // Page 1 exceeds the side limit. The byte check must stop before reaching it.
        let err = render(json!([id, id, null]), inline, 2 * image_size - 1).unwrap_err();
        assert!(err.contains(message), "{err}");
        assert!(render(roots.clone(), inline, pdf.len() - 1).unwrap_err().contains(message));
        assert_eq!(render(roots.clone(), inline, pdf.len()).unwrap().len(), pdf.len());
    }
}

#[test]
fn preview_inputs_require_real_numbers_a_positive_crop_and_a_bounded_budget() {
    for args in [
        json!({"previewScale":0}), json!({"previewScale":1.1}), json!({"previewScale":"0.5"}),
        json!({"maxPixels":0}), json!({"maxPixels":0.5}), json!({"maxPixels":67108865}),
        json!({"region":{"x":0,"y":0,"width":-1,"height":50}}),
        json!({"region":{"x":0,"y":0,"width":1,"height":0}}),
        json!({"region":{"width":2,"height":2}}), json!({"region":[0,0,1,1]}),
    ] {
        assert!(Request::from_args(&args, 1).is_err(), "{args}");
    }
}

#[test]
fn cache_requires_same_crop_scale_budget_target_revision_and_assets() {
    let db = Db::in_memory().expect("db");
    let cache = Screenshots::default();
    let doc = Arc::new(Document::empty("d", "Preview", 0.));
    let capture = |args, revision, degraded| {
        let request = Request::from_args(&args, revision).unwrap_or_else(|e| panic!("{}", e.0));
        cache.get_or_draw(&db, &doc, request, |_| Ok(Preview {
            image: Captured { bytes: vec![1], width: 1, height: 1, format: ImageFormat::Png, approximate: false, gpu_limited: false },
            scale: 1., region: [0., 0., 1., 1.],
            skipped_images: if degraded { vec![SkippedImage { node_id: "d".into(), reason: "blocked" }] } else { vec![] },
        })).unwrap_or_else(|e| panic!("{}", e.0))
    };
    for (args, revision) in [
        (json!({"previewScale":0.5}), 1), (json!({"maxPixels":10}), 1),
        (json!({"region":{"x":1,"y":2,"width":3,"height":4}}), 1),
        (json!({"rootId":"other"}), 1), (json!({}), 2),
    ] {
        let first = capture(json!({}), 1, false);
        assert!(Arc::ptr_eq(&first, &capture(json!({}), 1, false)));
        assert!(!Arc::ptr_eq(&first, &capture(args, revision, false)));
    }
    let first = capture(json!({}), 1, false);
    db.create_asset(None, "New image", "image/png", b"png").expect("new stamp");
    assert!(!Arc::ptr_eq(&first, &capture(json!({}), 1, false)));
    let degraded = capture(json!({}), 3, true);
    let ready = capture(json!({}), 3, false);
    assert!(!Arc::ptr_eq(&degraded, &ready));
    assert_eq!(metadata(&ready)["complete"], true);
}

#[test]
fn an_approximate_capture_is_incomplete_and_drawn_again() {
    let db = Db::in_memory().expect("db");
    let cache = Screenshots::default();
    let doc = Arc::new(Document::empty("d", "Preview", 0.));
    let capture = |approximate| {
        let request = Request::from_args(&json!({}), 1).unwrap_or_else(|e| panic!("{}", e.0));
        cache.get_or_draw(&db, &doc, request, |_| Ok(Preview {
            image: Captured { bytes: vec![1], width: 1, height: 1, format: ImageFormat::Png, approximate, gpu_limited: approximate },
            scale: 1., region: [0., 0., 1., 1.], skipped_images: vec![],
        })).unwrap_or_else(|e| panic!("{}", e.0))
    };
    let software = metadata(&capture(true));
    assert_eq!(software["complete"], false);
    assert!(software["limitation"].is_string());
    let recovered = metadata(&capture(false));
    assert_eq!(recovered["complete"], true);
    assert!(recovered.get("limitation").is_none());
}

#[test]
fn preview_is_a_scaled_root_local_crop_not_a_new_viewport() {
    let db = Db::in_memory().expect("db");
    let cache = Screenshots::default();
    let (doc, root) = sample(r#"<style>.disc{background:blue}@media (max-width:400px){.disc{background:red}}</style>
        <div style="position:absolute;left:137px;top:67px;width:640px;height:360px;background:white">
        <div class="disc" style="position:absolute;left:468px;top:100px;width:144px;height:144px"></div></div>"#);
    let capture = |mut args: Value| {
        args["rootId"] = json!(root);
        cache.png(&db, &doc, 1, &args).unwrap_or_else(|e| panic!("{}", e.0))
    };
    let decode = |shot: &Preview| image::load_from_memory(&shot.image.bytes).expect("PNG").to_rgb8();
    let full = capture(json!({}));
    assert_eq!(decode(&full).dimensions(), (640, 360));
    let half = decode(&capture(json!({"previewScale":0.5})));
    assert_eq!(half.dimensions(), (320, 180));
    assert_eq!(half.get_pixel(270, 86).0, [0, 0, 255]);
    let crop = decode(&capture(json!({"region":{"x":452,"y":84,"width":176,"height":176}})));
    assert_eq!(crop.dimensions(), (176, 176));
    assert_eq!(crop.get_pixel(88, 88).0, [0, 0, 255]);
    assert_eq!(crop.get_pixel(4, 4).0, [255, 255, 255]);
    let budget = capture(json!({"pixelRatio":2,"maxPixels":57600}));
    assert_eq!(budget.scale, 0.5);
    assert_eq!(decode(&budget), half);
    assert!(cache.png(&db, &doc, 1, &json!({"rootId":root,"region":{"x":700,"y":0,"width":10,"height":10}})).is_err());
}

#[test]
fn screenshot_reports_visible_nodes_not_image_sources_and_a_repair_clears_the_warning() {
    let db = Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "test".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, screenshots: &Default::default(), pages: &Default::default(), agent: &agent, presence: &Default::default() };
    let design = db.create("Cover").expect("create").id;
    let call = |name, mut args: Value| {
        args["designId"] = json!(design);
        ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
    };
    let shot = |args| {
        let result = call("getWebScreenshot", args);
        serde_json::from_str::<Value>(result[crate::tools::CONTENT_KEY][1]["text"].as_str().expect("metadata")).expect("JSON")
    };
    let html = r#"<div style="width:320px;height:80px;display:flex">
        <img style="width:80px;height:80px" src="/api/asset/asset_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa?signature=PRIVATE" alt="Missing record cover">
        <div style="width:80px;height:80px;background-image:url('file:///PRIVATE/host.png')"></div>
        <img style="width:80px;height:80px" src="data:image/png;base64,PRIVATE">
        <img style="display:none;width:80px;height:80px" src="asset:PRIVATE">
        </div>"#;
    let written = call("writeHtml", json!({"html":html}));
    let root = &written["rootIds"][0];
    let target = json!({"rootId":root});
    let meta = shot(target.clone());
    assert_eq!(meta["complete"], false);
    assert_eq!(meta["revision"], written["revision"]);
    assert_eq!(meta["target"]["rootId"], *root);
    assert!(!meta.to_string().contains("PRIVATE"));
    let reasons = meta["skippedImages"].as_array().expect("diagnostics");
    assert_eq!(reasons.len(), 3, "{meta}");
    let doc = db.get(&design).expect("document").document;
    let visible: Vec<_> = doc.index().children(root.as_str().expect("root")).iter()
        .filter(|id| doc.element(id).is_some()).cloned().collect();
    for (id, reason) in visible.iter().zip(["missing", "blocked", "decoding"]) {
        assert!(reasons.contains(&json!({"nodeId":id,"reason":reason})), "{meta}");
    }
    for format in ["html", "jsx"] {
        assert!(ctx.call("exportDesign", &json!({"designId":design,"rootId":root,"format":format})).is_err());
    }
    let crop = json!({"rootId":root,"region":{"x":0,"y":0,"width":80,"height":80}});
    assert_eq!(shot(crop.clone())["skippedImages"].as_array().expect("omissions").len(), 1);
    let png = call("getWebScreenshot", json!({"rootId":root}));
    let bytes = crate::base64_decode(png[crate::tools::CONTENT_KEY][0]["data"].as_str().expect("PNG")).expect("base64");
    let valid = db.create_asset(Some(&design), "Cover", "image/png", &bytes).expect("asset");
    call("writeHtml", json!({"replaceId":visible[0],"html":format!("<img style='width:80px;height:80px' src='asset:{valid}'>")}));
    let fixed = shot(crop);
    assert_eq!(fixed["skippedImages"], json!([]));
    assert_eq!(fixed["complete"], true);
}

#[test]
fn three_svg_reports_only_layers_that_survive_ancestor_clips() {
    let db = Db::in_memory().expect("db");
    for (style, visible) in [
        ("", false),
        ("transform:translateX(-60px)", true),
        ("filter:drop-shadow(-80px 0 0 red)", true),
        ("filter:drop-shadow(80px 0 0 red)", false),
    ] {
        let (doc, root) = sample(&format!(r#"<section style="position:relative;width:60px;height:80px;overflow:hidden">
            <div data-legacy-three="invalid" style="position:absolute;left:100px;top:10px;width:60px;height:60px;{style}"></div>
        </section>"#));
        let doc = Arc::new(legacy_three_doc(&doc));
        let child = doc.index().children(&root)[0].clone();
        let view = View::from_args(&json!({"rootId":root}));
        let mut meta = json!({});
        view.svg(&db, doc, &mut meta).unwrap_or_else(|e| panic!("{}", e.0));
        let skipped = if visible { json!([{"nodeId":child, "reason":"invalid-three-scene"}]) } else { json!([]) };
        assert_eq!(meta["skippedImages"], skipped, "{style}");
        assert_eq!(meta["complete"], !visible, "{style}: {meta}");
        assert_eq!(meta["warnings"] == json!([]), !visible, "{style}");
    }
}

#[test]
fn three_capture_reports_the_layer_over_budget_and_a_crop_can_render_it() {
    let db = Db::in_memory().expect("db");
    let data = include_str!("../../../sheet-model/tests/fixtures/three.json");
    let mut html = String::from("<section style='position:relative;width:340px;height:20px'>");
    for i in 0..17 {
        let scene = data.replace("16737792", &i.to_string());
        html.push_str(&format!("<div data-sheet-three='{scene}' style='position:absolute;left:{}px;top:0;width:20px;height:20px'></div>", i * 20));
    }
    let (doc, root) = sample(&(html + "</section>"));
    let last = doc.index().children(&root)[16].clone();
    let view = View::from_args(&json!({"rootId":root}));
    let images = design_images(&db, &doc);
    let opts = view.options(ImageFormat::Png, &images);
    let shot = |crop| preview(doc.clone(), &opts, PreviewOptions::new(1., None, crop).expect("options")).expect("capture");
    let rejected = |meta: &Value| {
        assert_eq!(meta["complete"], false);
        assert_eq!(meta["skippedImages"], json!([{"nodeId":last, "reason":"three-capture-budget"}]));
        assert!(meta.get("limitation").is_none());
    };
    let full = shot(None);
    assert!(full.image.approximate && !full.image.gpu_limited);
    rejected(&metadata(&full));
    let crop = shot(Some([320., 0., 20., 20.]));
    assert_eq!(metadata(&crop)["complete"], true);
    assert!(images.three_poster(&data.replace("16737792", "16")).is_some());
    rejected(&metadata(&shot(None)));
    let mut meta = json!({});
    view.svg(&db, doc, &mut meta).unwrap_or_else(|e| panic!("{}", e.0));
    rejected(&meta);
    assert!(meta["warnings"][0].as_str().is_some_and(|s| s.contains("capture budget")));
}

// Existing designs can predate validation of scene attributes on writes.
fn legacy_three_doc(doc: &Document) -> Document {
    Document::parse(doc.to_json().replace("data-legacy-three", sheet_model::three::ATTRIBUTE)).expect("legacy design")
}

#[test]
fn three_invalid_scene_is_reported_until_repaired_without_exposing_its_contents() {
    let db = Db::in_memory().expect("db");
    let design = db.create("Three.js").expect("design").id;
    let agent = crate::Agent { chat: None, session: "test".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, screenshots: &Default::default(), pages: &Default::default(), agent: &agent, presence: &Default::default() };
    let call = |name, mut args: Value| {
        args["designId"] = json!(design);
        ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
    };
    let html = r#"<section style="position:relative;width:180px;height:80px">
        <div data-name="Broken" data-legacy-three='{"PRIVATE":true}' style="position:absolute;left:100px;top:10px;width:60px;height:60px"></div>
        <div data-legacy-three="hidden" style="opacity:0;width:10px;height:10px"></div>
    </section>"#;
    let inserted = call("writeHtml", json!({"html":html}));
    let root = &inserted["rootIds"][0];
    let broken = &inserted["namedIds"]["Broken"];
    let record = db.get(&design).expect("design");
    db.save(&design, &legacy_three_doc(&record.document), record.summary.revision).expect("legacy row");
    let written = call("writeHtml", json!({"parentId":root,"html":"<span/>","preview":"final"}));
    let rejected = |meta: &Value| {
        assert_eq!(meta["complete"], false);
        assert_eq!(meta["skippedImages"], json!([{"nodeId":broken, "reason":"invalid-three-scene"}]));
        assert!(!meta.to_string().contains("PRIVATE"));
        assert!(meta.get("limitation").is_none(), "scene validation is independent of GPU support");
    };
    rejected(&written["preview"]);
    assert_ne!(written["finished"], true);
    let screenshot = |mut args: Value| {
        args["rootId"] = root.clone();
        let response = call("getWebScreenshot", args);
        serde_json::from_str::<Value>(response[CONTENT_KEY][1]["text"].as_str().expect("metadata")).expect("JSON")
    };
    rejected(&screenshot(json!({})));
    let crop = screenshot(json!({"region":{"x":0,"y":0,"width":80,"height":80}}));
    assert_eq!(crop["complete"], true);
    assert_eq!(crop["skippedImages"], json!([]));
    let dir = tempfile::tempdir().expect("exports");
    for format in ["png", "jpg", "webp", "pdf", "svg"] {
        let path = dir.path().join(format!("frame.{format}"));
        rejected(&call("exportDesign", json!({"rootId":root,"format":format,"path":path})));
    }
    let scene = include_str!("../../../sheet-model/tests/fixtures/three.json");
    let fixed = format!("<div data-sheet-three='{scene}' style='width:60px;height:60px'></div>");
    call("writeHtml", json!({"replaceId":broken,"html":fixed}));
    let after = screenshot(json!({}));
    assert_eq!(after["complete"], true);
    assert_eq!(after["skippedImages"], json!([]));
}

#[test]
fn web_images_still_render_and_http_failures_do_not_expose_the_request() {
    use image::ImageEncoder;
    use tiny_http::{Response, Server};
    let server = Server::http("127.0.0.1:0").expect("image host");
    let address = server.server_addr();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&[0, 0, 255], 1, 1, image::ExtendedColorType::Rgb8).expect("sample");
    let host = std::thread::spawn(move || {
        for _ in 0..2 {
            let request = server.recv_timeout(std::time::Duration::from_secs(15)).expect("host").expect("request");
            let status = if request.url().starts_with("/denied") { 403 } else { 200 };
            request.respond(Response::from_data(png.clone()).with_status_code(status)).expect("response");
        }
    });
    let (doc, root) = sample(&format!(r#"<div style="width:160px;height:80px;display:flex">
        <img style="width:80px;height:80px" src="http://{address}/cover?signature=PRIVATE">
        <img style="width:80px;height:80px" src="http://{address}/denied?signature=PRIVATE"></div>"#));
    let db = Db::in_memory().expect("db");
    let capture = Screenshots::default().png(&db, &doc, 1, &json!({"rootId":root})).unwrap_or_else(|e| panic!("{}", e.0));
    host.join().expect("host");
    let meta = metadata(&capture);
    assert_eq!(meta["skippedImages"].as_array().expect("omissions").len(), 1);
    assert_eq!(meta["skippedImages"][0]["reason"], "blocked");
    assert!(!meta.to_string().contains("http") && !meta.to_string().contains("PRIVATE"));
    let image = image::load_from_memory(&capture.image.bytes).expect("PNG").to_rgb8();
    assert_eq!(image.get_pixel(40, 40).0, [0, 0, 255]);
}

#[test]
fn an_unsized_screenshot_stays_within_the_preview_budget() {
    let db = Db::in_memory().expect("db");
    let cache = Screenshots::default();
    let (doc, root) = sample(r#"<div style="width:2000px;height:1600px;background:white"></div>"#);
    let shot = |mut args: Value| {
        args["rootId"] = json!(root);
        let shot = cache.png(&db, &doc, 1, &args).unwrap_or_else(|e| panic!("{}", e.0));
        shot.image.width * shot.image.height
    };
    assert!(shot(json!({})) <= super::PREVIEW_PIXELS);
    assert_eq!(shot(json!({"previewScale":1})), 3_200_000);
}
