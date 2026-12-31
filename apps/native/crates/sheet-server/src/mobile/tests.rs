use std::io::Read;

use serde_json::Value;
use sheet_model::{Operation, Transaction, html::Target, interactions::{Action, Interaction, Transition, Trigger}};

use super::*;

fn fixture() -> Document {
    let doc = Document::empty("mobile", "Review", 0.);
    let html = r##"<style>
        main {position:absolute;width:402px;height:874px;top:0;background:#f8f6f2}
        .panel {position:absolute;top:140px;left:20px;width:362px;height:240px;-sheet-material:liquid-glass;border-radius:22px}
        h1{color:#193005} .night h1{color:#ffeebb} button{height:42px;width:140px}
        </style>
        <main style="left:0"><h1>Read &#36;{untrusted} &amp; &quot;quotes&quot;</h1>
          <div class="panel"><input type="checkbox" role="switch" checked style="accent-color:#ea6323">
          <input type="range" min="0" max="1" step=".1" value=".4"><input type="password" value="never-copy-me" placeholder="Password">
          <button>Change</button><button>Next</button></div></main>
        <main style="left:450px"><button>Back</button></main>
        <main style="left:900px"><p>Unrelated screen</p></main>
        <div style="width:1440px;height:900px">Desktop-only content</div>"##;
    let plan = doc.import_html(html, Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&Transaction::new("Screens", plan.operations)).unwrap().document;
    let idx = doc.index();
    let (a, b) = (&doc.roots[0], &doc.roots[1]);
    let panel = &idx.children(a)[1];
    let bind = |id: &str, action| Operation::InteractionSet { id: id.into(), interactions: vec![Interaction {
        id: "press".into(), trigger: Trigger::Click, action,
    }] };
    let actions = vec![
        bind(&idx.children(panel)[3], Action::ToggleClass { target: a.clone(), class: "night".into() }),
        bind(&idx.children(panel)[4], Action::Navigate { frame: b.clone(), transition: Transition::Slide }),
        bind(&idx.children(b)[0], Action::Back),
    ];
    doc.apply(&Transaction::new("Wire", actions)).unwrap().document
}

fn read(zip: &[u8], path: &str) -> String {
    let mut opened = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
    let mut data = String::new();
    opened.by_name(path).unwrap().read_to_string(&mut data).unwrap();
    data
}

#[test]
fn mobile_artwork_is_scoped_bounded_and_not_a_flattened_screen() {
    let doc = Document::empty("art", "Artwork", 0.);
    let html = "<main style='width:402px;height:874px'><svg width='30' height='30' viewBox='0 0 30 30'><circle cx='15' cy='15' r='8' fill='red'/></svg><p>Editable</p><img src='file:///not-an-asset.png' style='width:20px;height:20px'></main>";
    let plan = doc.import_html(html, Target::Append { parent: None }).unwrap();
    let doc = Arc::new(doc.apply(&Transaction::new("Artwork", plan.operations)).unwrap().document);
    let project = export(&doc, None, &Images::default()).unwrap();
    let source = read(&project.bytes, "App.tsx");
    assert!(source.contains("Editable") && source.contains("./assets/art-0.png"));
    assert!(!source.contains("file:///"));
    assert_eq!(project.report.artwork, 1);
    let mut zip = zip::ZipArchive::new(Cursor::new(project.bytes)).unwrap();
    let mut header = [0; 24];
    zip.by_name("assets/art-0.png").unwrap().read_exact(&mut header).unwrap();
    assert_eq!(&header[..4], b"\x89PNG");
    assert!(u32::from_be_bytes(header[16..20].try_into().unwrap()) <= 60);
}

#[test]
fn expo_is_editable_native_tsx_with_only_reachable_mobile_screens() {
    let doc = Arc::new(fixture());
    let before = doc.to_json();
    let images = Images::default();
    let root = Some(doc.roots[0].as_str());
    let project = export(&doc, root, &images).expect("native project");
    assert_eq!((project.report.screens, project.report.states), (2, 3));
    let code = read(&project.bytes, "App.tsx");
    for token in ["from \"react-native\"", "export default function App()", "export function MainScreen(",
        "export function MainScreen2(", "<View ", "<Text ", "<Pressable ", "onPress=", "<Switch ", "<Slider ",
        "<TextInput ", "secureTextEntry", "<GlassView ", "StyleSheet.create(", "setVariant(1)", "setVariant(0)",
        "navigation.navigate(\"MainScreen2\")", "navigation.goBack()", "Read ${untrusted} & \\\"quotes\\\"", "#ffeebb"]
    {
        assert!(code.contains(token), "missing {token} in {code}");
    }
    for omitted in ["never-copy-me", "Unrelated screen", "Desktop-only", "<main", "<div", "<style", "WebView", "document.", "window.", "blood-native"] {
        assert!(!code.contains(omitted), "{omitted} in {code}");
    }
    assert_eq!(source(&doc, root, &images).expect("source").code, code);
    let package: Value = serde_json::from_str(&read(&project.bytes, "package.json")).unwrap();
    assert_eq!(package["main"], "index.ts");
    for dependency in ["react-native", "expo", "@react-native-community/slider", "expo-glass-effect", "@react-navigation/native-stack"] {
        assert!(package["dependencies"][dependency].is_string());
    }
    assert!(package["dependencies"]["blood-native"].is_null());
    assert!(read(&project.bytes, "index.ts").contains("registerRootComponent(App)"));
    assert!(read(&project.bytes, "tsconfig.json").contains("expo/tsconfig.base"));
    assert!(read(&project.bytes, "README.md").contains("npm start"));
    let report: Value = serde_json::from_str(&read(&project.bytes, "export-notes.json")).unwrap();
    assert_eq!(report["states"], 3);
    let page = source(&doc, None, &images).expect("page").code;
    assert!(page.contains("function Screens(") && page.contains("Unrelated screen") && !page.contains("Desktop-only"));
    assert_eq!(before, doc.to_json());
    assert!(images.is_empty(), "never populate the editor's image cache");
}

fn imported(html: &str) -> Arc<Document> {
    let doc = Document::empty("mobile", "Screens", 0.);
    let plan = doc.import_html(html, Target::Append { parent: None }).unwrap();
    Arc::new(doc.apply(&Transaction::new("Screens", plan.operations)).unwrap().document)
}

#[test]
fn eligibility_requires_a_visible_mobile_frame_and_respects_the_device_over_dimensions() {
    use sheet_model::frames::{FrameSpec, frame_node_with_device};
    let mut doc = Document::empty("mobile", "Scopes", 0.);
    let cases = [
        ("Phone", 390., 844., None, true),
        ("Small device", 195., 422., Some("iphone-16e"), true),
        ("Fold", 890., 626., Some("iphone-duo-unfolded"), true),
        ("Tablet", 820., 1180., None, true),
        ("iPad", 768., 1024., None, true),
        ("Pixel Tablet", 1280., 800., Some("pixel-tablet"), true),
        ("Desktop resized", 390., 844., Some("desktop-monitor"), false),
        ("Watch resized", 390., 844., Some("watch-46"), false),
        ("Desktop", 1440., 900., None, false),
        ("Laptop", 1280., 800., None, false),
        ("Slide", 1024., 768., None, false),
        ("Card", 400., 400., None, false),
        ("Paper", 595., 842., None, false),
        ("Poster", 1080., 1920., None, false),
        ("Empty", 0., 844., Some("iphone-16e"), false),
    ];
    let mut ops = Vec::new();
    for (i, (name, width, height, device, _)) in cases.iter().copied().enumerate() {
        let spec = FrameSpec { name, width, height, order: i as f64 + 1., left: 0., top: 0., parent: None };
        ops.push(Operation::NodeInsert { node: frame_node_with_device(spec, device.and_then(DeviceFrame::by_id)) });
    }
    doc = doc.apply(&Transaction::new("Scopes", ops)).unwrap().document;
    let images = Images::default();
    let (styled, layout) = sheet_render::lay_out(&doc, &None, &images);
    for ((name, _, _, _, expected), id) in cases.iter().zip(&doc.roots) {
        assert_eq!(available(&doc, &styled, &layout, Some(id)), *expected, "{name}");
    }
    assert_eq!(export(&Arc::new(doc), None, &images).unwrap().report.screens, cases.iter().filter(|c| c.4).count());
    let doc = imported("<main style='width:1440px;height:900px'><div style='width:390px;height:844px'></div></main>
        <main style='width:390px;height:844px;opacity:0'></main>
        <main style='width:390px;height:844px;visibility:hidden'></main>
        <img style='width:390px;height:844px' src='/unrelated.png'>");
    let (styled, layout) = sheet_render::lay_out(&doc, &None, &Images::embedded(images.asset_source()));
    assert!(!available(&doc, &styled, &layout, None));
    for id in ["missing", &doc.roots[0], &doc.index().children(&doc.roots[0])[0]] {
        assert!(!available(&doc, &styled, &layout, Some(id)));
        assert!(source(&doc, Some(id), &images).is_err());
    }
    assert!(export(&doc, None, &images).is_err());
}

#[test]
fn native_tsx_keeps_computed_paint_inline_type_and_portable_artwork() {
    let doc = imported(r##"<style>
        :root{--accent:#6741a4} .preview{height:844px;width:390px}
        .banner{width:330px;height:180px;background:linear-gradient(90deg,red 0%,blue 70%,black 100%);
          border-radius:8px 8px 12px 12px;box-shadow:2px 6px 12px -1px #00000022;transform:rotate(3deg)}
        .preview span{color:var(--accent);font-style:italic}
      </style><main class="preview" data-name='3 "cats"'>
      <h1>Hello <span>街 🐈</span></h1>
      <div class="banner"><svg width="32" height="32" viewBox="0 0 32 32"><circle cx="16" cy="16" r="8" fill="white"/></svg></div>
      <div style="overflow-x:scroll;height:42px;width:300px"><div style="height:32px;width:720px">Scroll</div></div>
      <input type="PASSWORD" value="sensitive" placeholder="&quot; &amp; {x}">
      <input type="hidden" value="token123"><input type="checkbox" checked><input type="radio" name="r"><input type="radio" name="r">
      <textarea placeholder="Message"></textarea>
      <div style="display:none">Private draft</div><img src="file:///not-an-asset.png">
      <a style="display:block" href="https://example.com/privacy">Privacy</a></main>"##);
    let images = Images::default();
    let project = export(&doc, None, &images).unwrap();
    let code = read(&project.bytes, "App.tsx");
    for token in ["C3CatsScreen", "街 🐈", "fontStyle: \"italic\"", "#6741a4", "<LinearGradient", "locations={[0, 0.7, 1]}",
        "borderBottomLeftRadius: 12 * scale", "boxShadow:", "transform: [{ matrix:", "horizontal nestedScrollEnabled",
        "secureTextEntry", "multiline", "accessibilityRole=\"radio\"", "accessibilityRole=\"checkbox\"",
        "Linking.openURL(\"https://example.com/privacy\")", "require(\"./assets/art-0.png\")"]
    {
        assert!(code.contains(token), "missing {token} in {code}");
    }
    for omitted in ["file://", "sensitive", "token123", "Private draft", "data:image/png", "@react-navigation", "expo-glass-effect"] {
        assert!(!code.contains(omitted), "found {omitted}");
    }
    assert_eq!(project.report.artwork, 1);
    assert!(!project.report.warnings.is_empty());
    let package = read(&project.bytes, "package.json");
    assert!(package.contains("expo-linear-gradient") && !package.contains("expo-glass-effect") && !package.contains("react-native-screens"));
    let inline = source(&doc, None, &images).unwrap().code;
    assert!(inline.contains("data:image/png;base64,iVBOR") && !inline.contains("require("));
    assert!(inline.contains("artwork[\"art-0.png\"]"));
}

#[test]
fn mobile_tsx_omits_unsupported_overline_and_preserves_native_decorations() {
    let doc = imported("<main style='width:390px;height:844px'><p style='text-decoration:overline'>Lined</p><p style='text-decoration:underline overline'>Both</p><p>Plain <span style='text-decoration:overline line-through'>struck</span></p></main>");
    let out = source(&doc, None, &Images::default()).unwrap();
    assert!(!out.code.contains("textDecorationLine: \"overline\""), "{}", out.code);
    assert!(!out.code.contains("underline overline") && !out.code.contains("overline line-through"), "{}", out.code);
    assert!(out.code.contains("textDecorationLine: \"underline\""), "{}", out.code);
    assert!(out.code.contains("textDecorationLine: \"line-through\""), "{}", out.code);
    assert!(out.report.warnings.iter().any(|w| w.contains("overline")), "{:?}", out.report.warnings);
}

#[test]
fn mcp_expo_serves_zip_and_portable_tsx_and_rejects_invalid_scopes_before_writing() {
    use serde_json::json;
    let db = sheet_db::Db::in_memory().unwrap();
    let id = db.create("Mobile app").unwrap().id;
    let agent = crate::Agent { chat: None, session: "s".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let call = |tool: &str, mut args: Value| {
        args["designId"] = json!(id);
        ctx.call(tool, &args).map_err(|e| e.0)
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Mobile.zip");
    let file = dir.path().join("App.tsx");
    let page = call("createPage", json!({"name":"Mobile","open":true})).unwrap()["pageId"].clone();
    let phone = call("writeHtml", json!({
        "pageId":page, "preset":"iPhone 18 Pro", "name":"Settings",
        "statusBar":{"time":"13:37","battery":77},
        "html":"<h1>Notifications</h1><p>Daily reminder at 9:43</p>"
    })).unwrap()["frameId"].clone();
    let desktop = call("createFrame", json!({"pageId":page,"preset":"Desktop"})).unwrap()["frameId"].clone();
    call("writeHtml", json!({"parentId":desktop,"html":"<p>Desktop stuff</p>"})).unwrap();
    let before = db.revision(&id).unwrap();
    for tool in ["exportDesign", "exportCode"] {
        assert!(call(tool, json!({"format":"expo"})).is_err(), "Page 1 is empty");
        for root in [&desktop, &Value::Null, &json!("missing")] {
            assert!(call(tool, json!({"format":"expo","rootId":root,"path":path})).is_err());
            assert!(!path.exists());
        }
        assert!(call(tool, json!({"format":"expo","fullCss":true,"rootId":page})).is_err());
    }
    assert!(call("exportCode", json!({"format":"expo","language":"jsx","rootId":phone})).is_err());
    assert!(call("exportDesign", json!({"format":"expo","styling":"tailwind","rootId":phone})).is_err());
    let inline = call("exportDesign", json!({"format":"expo","rootId":page})).unwrap();
    assert_eq!(inline["mimeType"], "application/zip");
    assert_eq!(inline["encoding"], "base64");
    assert_eq!(inline["filename"], "mobile-app.zip");
    assert_eq!(inline["expo"]["screens"], 1);
    let zip = sheet_db::b64::decode(inline["data"].as_str().unwrap()).unwrap();
    let tsx = read(&zip, "App.tsx");
    assert!(tsx.contains("SettingsScreen") && tsx.contains("Notifications") && tsx.contains("Daily reminder at 9:43"));
    assert!(!tsx.contains("13:37") && !tsx.contains("Desktop stuff"));
    let code = call("exportCode", json!({"format":"expo","language":"tsx","rootId":phone})).unwrap();
    assert_eq!(code["code"], tsx);
    assert_eq!(code["revision"].as_i64(), before);
    let write = json!({"format":"expo","rootId":phone,"path":path});
    call("exportDesign", write.clone()).unwrap();
    assert_eq!(read(&std::fs::read(&path).unwrap(), "App.tsx"), tsx);
    assert!(call("exportDesign", write).unwrap_err().contains("confirmed"));
    let write = json!({"format":"expo","rootId":phone,"path":file});
    call("exportCode", write.clone()).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), tsx);
    assert!(call("exportCode", write).is_err());
    assert_eq!(db.revision(&id).unwrap(), before);
}

#[test]
fn inline_links_and_safe_text_survive_without_hidden_spans_or_authored_scripts() {
    let doc = imported(r#"<main data-name='9 &quot;screen&quot;' style="width:390px;height:844px">
        <p>Read <a href="https://example.com/help"><b>help</b></a>
           <span style="visibility:hidden">PRIVATE</span><span style="opacity:0">HIDDEN</span>
           <span>or &lt;/Text&gt; &amp; &#36;{x} &#123;alert(1)&#125;</span></p>
        <a style="display:block" aria-disabled="true" href="https://example.com/blocked">Blocked</a>
        <input type="hidden" value="sensitive"><button disabled>Disabled</button></main>"#);
    let code = source(&doc, None, &Images::default()).expect("source").code;
    assert!(code.contains("Linking.openURL(\"https://example.com/help\")") && code.contains("accessibilityRole=\"link\""), "{code}");
    assert!(code.contains("{\"or </Text> & ${x} {alert(1)}\"}"), "{code}");
    for omitted in ["PRIVATE", "HIDDEN", "sensitive", "https://example.com/blocked"] {
        assert!(!code.contains(omitted), "{omitted} leaked into {code}");
    }
}

#[test]
fn the_cached_desktop_path_does_not_read_artwork_on_other_screens() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let doc = imported("<main style='width:390px;height:844px'><p>Local</p></main>
        <main style='width:1440px;height:900px'><img src='asset:unused'></main>");
    let (styled, layout) = sheet_render::lay_out(&doc, &None, &Images::default());
    let reads = Arc::new(AtomicUsize::new(0));
    let calls = reads.clone();
    let images = Images::embedded(Arc::new(move |_| { calls.fetch_add(1, Ordering::Relaxed); None }));
    let request = crate::export::Request { format: crate::export::Format::ExpoTsx, root: Some(doc.roots[0].clone()), scale: 1., embed_fonts: false, svg: None };
    let file = request.mobile(&doc, &images, Some((&styled, &layout))).expect("reuse layout");
    let crate::export::Rendered::Bytes(bytes) = file else { panic!("TSX") };
    assert!(String::from_utf8(bytes).unwrap().contains("Local"));
    assert_eq!(reads.load(Ordering::Relaxed), 0);
    assert!(images.is_empty());
}

#[test]
fn artwork_is_shared_across_controls_and_states_without_going_to_the_network() {
    let mut buffer = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(8, 8, image::Rgba([56, 122, 240, 255]))
        .write_to(&mut buffer, image::ImageFormat::Png).unwrap();
    let png = buffer.into_inner();
    let data = format!("data:image/png;base64,{}", sheet_db::b64::encode(&png));
    let doc = imported(&format!("<main style='width:390px;height:844px'>
        <img src='asset:picture' alt='Cover' style='width:30px;height:20px;object-fit:cover'>
        <img src='{data}' style='width:30px;height:20px'>
        <img src='https://invalid.example/path.png' style='width:30px;height:20px'></main>"));
    let assets = Arc::new(move |id: &str| (id == "picture").then(|| png.clone()));
    let images = Images::web_through(assets, |_| panic!("unexpected remote fetch"));
    let project = export(&doc, None, &images).unwrap();
    let code = read(&project.bytes, "App.tsx");
    assert_eq!(project.report.artwork, 1);
    assert_eq!(code.matches("require(\"./assets/art-0.png\")").count(), 2);
    assert!(code.contains("resizeMode=\"cover\"") && code.contains("accessibilityLabel={\"Cover\"}"));
    assert!(!code.contains("invalid.example") && !project.report.warnings.is_empty());
    let inline = source(&doc, None, &images).unwrap().code;
    assert_eq!(inline.matches("data:image/png;base64,").count(), 1);
    for module in [&code, &inline] {
        let pictures: Vec<_> = module.lines().filter(|line| line.contains("<Image source=")).collect();
        assert_eq!(pictures.len(), 2);
        assert!(pictures.iter().all(|line| line.contains("width: \"100%\", height: \"100%\"")),
            "static and inline sources must both fit the measured box: {pictures:?}");
    }
}

#[test]
fn the_os_owns_the_status_bar_and_only_the_safe_area_survives() {
    use sheet_model::frames::status;
    let doc = imported(r#"<main data-name="Inbox" data-sheet-device="iphone-18-pro"
        data-sheet-status-time="13:37" data-sheet-status-battery="77" data-sheet-status-signal="2"
        data-sheet-status-wifi="off" data-sheet-status-tone="dark" style="width:402px;height:874px">
        <div data-name="Status Bar / iPhone" style="height:54px;width:402px">
          <span>9:41</span><svg width="20" height="10"><rect width="20" height="10" /></svg>
        </div>
        <h1>Inbox</h1><p>Meet at 9:43</p><p data-name="Order status">Shipped</p>
        </main>"#);
    let id = doc.roots[0].clone();
    assert_eq!(doc.element(&id).unwrap().attributes.get(status::TIME).map(String::as_str), Some("13:37"));
    let images = Images::default();
    let code = source(&doc, Some(&id), &images).unwrap().code;
    let project = export(&doc, None, &images).unwrap();
    assert_eq!(project.report.artwork, 0, "bar artwork never enters the ZIP");
    assert_eq!(code, read(&project.bytes, "App.tsx"));
    assert!(code.contains("insets.top - 62 * scale") && code.contains("Meet at 9:43") && code.contains("Shipped"));
    let mut other = (*doc).clone();
    let sheet_model::Node::Element(frame) = other.nodes.get_mut(&id).unwrap() else { panic!("frame") };
    for key in [status::TIME, status::BATTERY, status::SIGNAL, status::WIFI, status::TONE] {
        frame.attributes.remove(key);
    }
    assert_eq!(code, source(&Arc::new(other), None, &images).unwrap().code);
    for file in ["App.tsx", "index.ts", "app.json", "package.json", "export-notes.json"] {
        let contents = read(&project.bytes, file);
        for omitted in ["13:37", "9:41", "StatusBar", "status-bar", "data-sheet-status", "iphone-18-pro", "androidStatusBar"] {
            assert!(!contents.contains(omitted), "{omitted} leaked into {file}");
        }
    }
}

#[test]
fn an_imported_status_bar_reserves_space_once_without_hiding_app_content() {
    let doc = imported(r#"<main style="width:390px;height:844px">
        <header class="ios-status-bar" style="height:48px">10:03</header>
        <div style="height:100px">Welcome</div>
        <section class="status-bar" style="height:40px">Upload complete</section>
        </main>"#);
    let code = source(&doc, None, &Images::default()).unwrap().code;
    assert!(!code.contains("10:03") && code.contains("Upload complete") && code.contains("Welcome"), "{code}");
    assert!(code.contains("insets.top - 48 * scale"), "{code}");
}

#[test]
fn explicit_control_actions_keep_native_values_and_delay_cleanup() {
    let doc = imported("<main style='width:390px;height:844px'><input type='checkbox' role='switch' aria-label='Updates'><p>Local</p></main>
        <main style='width:390px;height:844px'>Details</main><main style='width:1440px;height:900px'>Desktop</main>");
    let toggle = doc.index().children(&doc.roots[0])[0].clone();
    let op = |id: &str, trigger: Trigger, action: Action| Operation::InteractionSet {
        id: id.into(), interactions: vec![Interaction { id: "action".into(), trigger, action }],
    };
    let actions = vec![
        op(&toggle, Trigger::Click, Action::Navigate { frame: doc.roots[1].clone(), transition: Transition::Slide }),
        op(&doc.roots[1], Trigger::AfterDelay { ms: 1750 }, Action::Back),
    ];
    let doc = Arc::new(doc.apply(&Transaction::new("Link", actions)).unwrap().document);
    let code = source(&doc, Some(&doc.roots[0]), &Images::default()).unwrap().code;
    assert!(code.contains("onValueChange={value => { setValueUpdates_"), "{code}");
    assert!(code.contains("navigation.navigate(") && code.contains("useFocusEffect(useCallback("));
    assert!(code.contains("1750") && code.contains("clearTimeout(timer)") && !code.contains("Desktop"));

    let jump = op(&toggle, Trigger::Click, Action::Navigate { frame: doc.roots[2].clone(), transition: Transition::Slide });
    let off_page = Arc::new(doc.apply(&Transaction::new("Nonmobile link", vec![jump])).unwrap().document);
    let source = source(&off_page, Some(&off_page.roots[0]), &Images::default()).unwrap();
    assert_eq!(source.report.screens, 1);
    assert!(!source.code.contains("Desktop") && !source.code.contains("@react-navigation"));
    assert!(source.code.contains("A navigation target outside the mobile frames"));
}

#[test]
fn page_limits_leave_a_small_selected_flow_exportable() {
    let doc = imported(&"<main style='width:390px;height:844px'>Screen</main>".repeat(MAX_SCREENS + 1));
    let images = Images::default();
    let error = export(&doc, None, &images).expect_err("page is too large");
    assert!(error.contains("24 screens"));
    assert_eq!(export(&doc, Some(&doc.roots[5]), &images).unwrap().report.screens, 1);
}

fn bind(id: &str, trigger: Trigger, actions: Vec<Action>) -> Operation {
    Operation::InteractionSet {
        id: id.into(),
        interactions: actions.into_iter().enumerate().map(|(i, action)| Interaction {
            id: format!("action-{i}"), trigger: trigger.clone(), action,
        }).collect(),
    }
}

#[test]
fn explicit_visibility_restores_blocks_and_inline_text_but_not_transparent_subtrees() {
    let doc = imported(r#"<main style="width:390px;height:844px">
        <div style="visibility:hidden;background:#57ed98;transform:translateX(12px)" aria-label="HIDDEN">
          <button style="visibility:visible">Continue</button><input value="PRIVATE">
          <p>HIDE BEFORE <span style="visibility:visible">Visible text</span> HIDE AFTER</p>
        </div>
        <p>Read <span style="visibility:hidden">HIDDEN <b style="visibility:visible">More</b></span></p>
        <div style="opacity:0"><button style="visibility:visible">TRANSPARENT</button></div>
        <p>Start <span style="opacity:0"><span style="visibility:visible">INVISIBLE</span></span></p>
        </main>"#);
    let code = source(&doc, None, &Images::default()).expect("visible children").code;
    for text in ["Continue", "Visible text", "More", "Read", "Start", "Pressable"] {
        assert!(code.contains(text), "missing {text} in {code}");
    }
    for text in ["HIDDEN", "HIDE BEFORE", "HIDE AFTER", "PRIVATE", "TRANSPARENT", "INVISIBLE", "#57ed98"] {
        assert!(!code.contains(text), "unexpected {text} in {code}");
    }
}

#[test]
fn a_status_bar_only_reserves_space_in_the_state_that_displays_it() {
    let doc = imported(r#"<style>.ios-status-bar {display:none;height:48px} .open .ios-status-bar{display:block}</style>
        <main style="width:390px;height:844px"><div class="ios-status-bar">12:34</div><button>Toggle</button></main>"#);
    let root = &doc.roots[0];
    let button = doc.index().children(root)[1].clone();
    let op = bind(&button, Trigger::Click, vec![Action::ToggleClass { target: root.clone(), class: "open".into() }]);
    let doc = Arc::new(doc.apply(&Transaction::new("Show mock bar", vec![op])).expect("toggle").document);
    let code = source(&doc, None, &Images::default()).expect("two states").code;
    assert!(!code.contains("12:34"));
    assert!(code.contains("insets.top - ([0, 48][variant] ?? 0) * scale"), "{code}");
}

#[test]
fn cross_screen_mutations_warn_once_without_adding_empty_states_or_losing_navigation() {
    let doc = imported("<main style='width:390px;height:844px'><button>Open</button></main>
        <main data-name='Details' style='width:390px;height:844px'><p>Next</p></main>");
    let index = doc.index();
    let start = &doc.roots[0];
    let end = &doc.roots[1];
    let target = &index.children(end)[0];
    let op = bind(&index.children(start)[0], Trigger::Click, vec![
        Action::SetAttribute { target: target.clone(), name: "hidden".into(), value: Some(String::new()) },
        Action::ToggleClass { target: target.clone(), class: "dark".into() },
        Action::Navigate { frame: end.clone(), transition: Transition::Slide },
    ]);
    let linked = Arc::new(doc.apply(&Transaction::new("Open", vec![op])).expect("links").document);
    let project = export(&linked, Some(start), &Images::default()).expect("linked frame");
    assert_eq!((project.report.screens, project.report.states), (2, 2));
    assert_eq!(project.report.warnings.len(), 1);
    let code = read(&project.bytes, "App.tsx");
    assert!(code.contains("navigation.navigate(\"DetailsScreen\")"));
    assert!(!code.contains("setVariant("));
    for text in [code, read(&project.bytes, "export-notes.json")] {
        assert!(text.contains("Changes to layers on other screens"), "{text}");
    }
}

#[test]
fn delays_run_once_per_screen_visit_and_survive_a_variant_hiding_the_timer() {
    let doc = imported(r#"<style>.open .later { display:none }</style>
        <main data-name="Home" style="width:390px;height:844px">
            <div>Start</div><div class="later">Continue</div>
        </main><main data-name="Details" style="width:390px;height:844px">Finish</main>"#);
    let home = &doc.roots[0];
    let index = doc.index();
    let controls = index.children(home);
    let early = bind(&controls[0], Trigger::AfterDelay { ms: 100 }, vec![
        Action::ToggleClass { target: home.clone(), class: "open".into() },
    ]);
    let later = bind(&controls[1], Trigger::AfterDelay { ms: 200 }, vec![
        Action::Navigate { frame: doc.roots[1].clone(), transition: Transition::Slide },
    ]);
    let single = Arc::new(doc.apply(&Transaction::new("One timer", vec![early.clone()])).expect("single timer").document);
    let single = source(&single, Some(home), &Images::default()).expect("single screen").code;
    assert_eq!(single.matches("setTimeout(").count(), 1);
    assert!(single.contains("useEffect(() =>") && single.contains("}, []);"));
    let linked = Arc::new(doc.apply(&Transaction::new("Two timers", vec![early, later])).expect("delays").document);
    let code = source(&linked, Some(home), &Images::default()).expect("two timers").code;
    assert_eq!(code.matches("setTimeout(").count(), 2, "{code}");
    assert_eq!(code.matches("clearTimeout(timer)").count(), 2);
    assert_eq!(code.matches("useFocusEffect(useCallback(").count(), 2);
    assert_eq!(code.matches("}, [navigation]));").count(), 2);
    assert!(code.contains("setVariant(current => [1, 0][current] ?? current); }, 100);"), "{code}");
    assert!(code.contains("navigation.navigate(\"DetailsScreen\"); }, 200);"), "{code}");
}

#[test]
fn a_radio_changed_by_a_later_action_starts_unchecked() {
    let doc = imported("<main style='width:390px;height:844px'><button>Choose</button><button>Clear</button>
        <input type='radio' name='size'><input type='radio' name='size'></main>");
    let index = doc.index();
    let children = index.children(&doc.roots[0]);
    let change = |value| Action::SetAttribute { target: children[3].clone(), name: "checked".into(), value };
    let actions = vec![
        bind(&children[0], Trigger::Click, vec![change(Some(String::new()))]),
        bind(&children[1], Trigger::Click, vec![change(None)]),
    ];
    let doc = Arc::new(doc.apply(&Transaction::new("Radio", actions)).expect("actions").document);
    let code = source(&doc, None, &Images::default()).expect("radio").code;
    assert_eq!(code.matches("= useState(\"\");").count(), 1, "{code}");
    assert_eq!(code.matches("const [valueSize_").count(), 1);
    assert!(code.contains("setVariant(1); setValueSize_"));
    assert!(code.contains("setVariant(0); setValueSize_"));
    assert!(code.contains("value => value ===") && code.contains("? \"\" : value)"));
}

#[test]
fn a_hidden_timer_mutates_the_active_state_without_reverting_other_changes() {
    let doc = imported(r#"<style>.running .pending {display:none} .success .done {background:#123456}</style>
        <main style="width:390px;height:844px">
            <div>Begin</div><div class="pending">Pending</div><div class="done">Result</div>
        </main>"#);
    let home = &doc.roots[0];
    let index = doc.index();
    let children = index.children(home);
    let toggle = |class: &str| Action::ToggleClass { target: home.clone(), class: class.into() };
    let actions = vec![
        bind(&children[0], Trigger::AfterDelay { ms: 100 }, vec![toggle("running")]),
        bind(&children[1], Trigger::AfterDelay { ms: 200 }, vec![toggle("success")]),
    ];
    let changed = Arc::new(doc.apply(&Transaction::new("Time", actions)).expect("timers").document);
    let prepared = prepare(&changed, Some(home), &Images::default(), None).expect("delayed states");
    let scenes = &prepared.design.screens[0].scenes;
    let active = scenes[0].timers[&children[0]].next.expect("first deadline");
    let finished = scenes[active].timers[&children[1]].next.expect("second deadline");
    assert!(scenes[finished].layers.iter().any(|l| l.paint.fill == 0xff123456));
    assert!(!scenes[finished].layers.iter().any(|l| l.text.contains("Pending")));
}

#[test]
fn a_delay_first_seen_in_a_later_scene_has_transitions_for_earlier_scenes() {
    let doc = imported(r#"<style>.alarm {display:none} .show .alarm {display:block}</style>
        <main style="width:390px;height:844px"><button>Show</button><div class="alarm">Clock</div></main>"#);
    let home = &doc.roots[0];
    let index = doc.index();
    let children = index.children(home);
    let actions = vec![
        bind(&children[0], Trigger::Click, vec![Action::ToggleClass { target: home.clone(), class: "show".into() }]),
        bind(&children[1], Trigger::AfterDelay { ms: 500 }, vec![Action::SetAttribute {
            target: home.clone(), name: "data-ready".into(), value: Some("yes".into()),
        }]),
    ];
    let changed = Arc::new(doc.apply(&Transaction::new("Time", actions)).expect("timers").document);
    let prepared = prepare(&changed, Some(home), &Images::default(), None).expect("delayed states");
    let scenes = &prepared.design.screens[0].scenes;
    assert!(!scenes[0].layers.iter().any(|l| l.text.contains("Clock")));
    assert!(scenes[0].timers[&children[1]].next.is_some());
    assert_eq!(prepared.source().expect("code").code.matches("setTimeout(").count(), 1);
}

#[test]
fn expo_uses_the_same_aria_tab_states_as_live() {
    let doc = imported("<main style='width:402px;height:874px'><div role='tablist'>
        <button role='tab' aria-selected='true' aria-controls='one'>Today</button>
        <button role='tab' aria-selected='false' aria-controls='two'>Week</button>
        </div><div id='one'>Morning</div><div id='two' hidden>Monday</div></main>");
    let out = source(&doc, None, &Images::default()).expect("tabs");
    assert_eq!(out.report.states, 2);
    for text in ["Morning", "Monday", "setVariant(0)", "setVariant(1)"] {
        assert!(out.code.contains(text), "{text}");
    }
}

#[test]
fn independent_aria_toggles_cannot_make_an_existing_mobile_project_unexportable() {
    let rows = "<button role='switch' aria-checked='false'>Save train</button>".repeat(11);
    let doc = imported(&format!("<main style='width:402px;height:874px'>
        <input type='checkbox' switch><button data-state='off' aria-pressed='false'>Lock</button>{rows}</main>"));
    let out = source(&doc, None, &Images::default()).expect("bounded export");
    assert_eq!(out.report.states, 2, "the kit toggle still works");
    assert!(out.code.contains("<Switch ") && out.code.contains("setVariant(1)"));
    assert!(out.report.warnings.iter().any(|w| w.contains("ARIA toggles")));

    let listbox = "<div role='listbox'><div role='option' aria-selected='true'>1</div>        <div role='option' aria-selected='false'>2</div><div role='option' aria-selected='false'>3</div>        <div role='option' aria-selected='false'>4</div><div role='option' aria-selected='false'>5</div></div>";
    let lists_doc = imported(&format!("<main style='width:402px;height:874px'>{listbox}{listbox}</main>"));
    let lists_out = source(&lists_doc, None, &Images::default()).expect("two 5-option listboxes fall back to static");
    assert_eq!(lists_out.report.states, 1);
    assert!(lists_out.report.warnings.iter().any(|w| w.contains("ARIA toggles")));

    let custom_state = "<button role='switch' aria-checked='false' data-state='custom'>Toggle</button>".repeat(5);
    let custom_out = source(&imported(&format!("<main style='width:402px;height:874px'>{custom_state}</main>")), None, &Images::default())
        .expect("unrecognized data-state falls back to static");
    assert_eq!(custom_out.report.states, 1);
    assert!(custom_out.report.warnings.iter().any(|w| w.contains("ARIA toggles")));

    let empty_controls = "<button role='switch' aria-checked='false' aria-controls=''>Toggle</button>".repeat(5);
    let empty_out = source(&imported(&format!("<main style='width:402px;height:874px'>{empty_controls}</main>")), None, &Images::default())
        .expect("empty aria-controls falls back to static");
    assert_eq!(empty_out.report.states, 1);
    assert!(empty_out.report.warnings.iter().any(|w| w.contains("ARIA toggles")));
}
