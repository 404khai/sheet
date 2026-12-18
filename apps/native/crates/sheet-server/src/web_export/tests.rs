use super::*;
use sheet_model::{Transaction, html::Target};

fn sample(html: &str) -> (Document, String) {
    let doc = Document::empty("d", "Export", 0.);
    let plan = doc.import_html(html, Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&Transaction::new("Fixture", plan.operations)).expect("apply").document;
    (doc, plan.roots[0].clone())
}

#[test]
fn hidden_content_does_not_load_assets_or_escape_through_a_direct_export() {
    let db = Db::in_memory().expect("db");
    let (doc, root) = sample("<main><span>Visible</span><section><img src='/api/asset/asset_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'><p>Private</p></section></main>");
    let hidden = doc.index().children(&root)[1].clone();
    let child = doc.index().children(&hidden)[1].clone();
    let doc = doc.apply(&Transaction::new("Hide", vec![sheet_model::Operation::LayerSetState {
        id: hidden, state: sheet_model::LayerState { hidden: true, locked: false },
    }])).expect("hide").document;
    for lang in [None, Some(Lang::Jsx)] {
        let content = code(&db, &doc, Some(&root), Styling::Inline, lang).expect("portable");
        assert!(content.contains("Visible"));
        assert!(!content.contains("Private"));
        assert!(code(&db, &doc, Some(&child), Styling::Inline, lang).is_err());
    }
}

#[test]
fn small_frame_stays_small_after_adding_a_catalog_of_unrelated_styles() {
    let db = Db::in_memory().expect("db");
    let agent = crate::Agent { session: "test".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, screenshots: &Default::default(), pages: &Default::default(), agent: &agent, presence: &Default::default() };
    let design = db.create("Small").expect("create").id;
    let call = |name, mut args: Value| {
        args["designId"] = json!(design);
        ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
    };
    let frame = call("createFrame", json!({"name":"Small","width":400,"height":70}));
    let root = &frame["frameId"];
    call("writeHtml", json!({"parentId":root,"html":"<div data-name='Only' style='font-size:20px'>Only here</div>"}));
    let jsx = json!({"rootId":root,"language":"jsx"});
    let baseline = call("exportCode", jsx.clone());
    let page = call("createPage", json!({"name":"Catalog","open":true}));
    let other = call("createFrame", json!({"pageId":page["pageId"],"name":"Long list","width":500,"height":24000}));
    let variables: serde_json::Map<_,_> = (0..200).map(|i| (format!("tone-{i}"), json!(format!("#{:06x}", 24576 + i*17)))).collect();
    call("setVariables", json!({"variables":variables}));
    let rules: String = (0..200).map(|i| format!(".row{i}{{color:var(--tone-{i});font-size:14px;line-height:20px}}")).collect();
    let rows: String = (0..1600).map(|i| format!("<div class='row{}' data-name='Record {i:04}'>Text {i}</div>", i%200)).collect();
    call("writeHtml", json!({"parentId":other["frameId"],"html":format!("<style>{rules}</style><div>{rows}</div>")}));
    let small = call("exportCode", jsx);
    assert_eq!(small["code"], baseline["code"]);
    assert!(small["code"].as_str().expect("compact module").len() < 650);
    let full = call("exportCode", json!({"rootId":root,"fullCss":true}));
    let code = full["code"].as_str().expect("full module");
    assert!(code.contains(".row199") && code.contains("--tone-199:"));
    assert!(!code.contains("Record 1599"));
    for format in ["html", "tsx", "jsx"] {
        let scoped = call("exportDesign", json!({"format":format,"rootId":root}));
        let code = scoped["data"].as_str().expect("scoped");
        assert!(code.contains("Only here") && !code.contains(".row199") && !code.contains("--tone-"));
        let full = call("exportDesign", json!({"format":format,"rootId":root,"fullCss":true}));
        assert!(full["data"].as_str().is_some_and(|s| s.contains(".row199")));
    }
}

#[test]
fn conservative_css_keeps_future_states_aliases_modes_keyframes_and_conditional_assets() {
    let db = Db::in_memory().expect("db");
    let image = db.create_asset(None, "Cover", "image/png", b"png").expect("asset");
    let (doc, root) = sample(&format!(r#"<style>
        :root{{--ink:var(--blue);--blue:blue;--dim:gray;--anim:pulse;--key:red;--unknown:yellow;--lost:black}}
        [data-theme="night"]{{--blue:navy;--lost:brown}}
        @media (max-width:240px){{.card:hover{{color:var(--ink,var(--dim));animation:var(--anim) 1s}}}}
        @container (min-width:800px){{.panel > .card:focus{{border-color:var(--blue)}}}}
        @supports (not-a-css-prop:abc){{.card{{color:green}}}}
        .card::before{{color:var(--unknown);background-image:url(asset:{image})}}
        @keyframes pulse{{from{{color:var(--key)}}to{{opacity:0}}}}
        @keyframes elsewhere{{to{{color:var(--lost)}}}}
        .row199{{background-image:url(asset:missing);color:var(--lost)}}
        </style><div class='card'>Radio</div>"#));
    let before = doc.to_json();
    for react in [None, Some(Lang::Jsx)] {
        let export = export(&db, &doc, Some(&root), Styling::Inline, react, Options::default()).expect("export");
        for expected in ["--ink:var(--blue)", "--blue:navy", "--dim:gray", "--key:red", "--unknown:yellow",
            "@media", ".card:hover", "@container", ".panel > .card:focus", "@supports", ".card::before",
            "@keyframes pulse", "data:image/png;base64,cG5n"] {
            assert!(export.code.contains(expected), "missing {expected}: {}", export.code);
        }
        for other in ["--lost", ".row199", "elsewhere", "asset:"] { assert!(!export.code.contains(other), "{other}"); }
        assert!(export.warnings.iter().any(|w| w.contains("uncertain")));
    }
    assert_eq!(doc.to_json(), before);
}

#[test]
fn fragments_keep_inherited_custom_properties_for_descendants() {
    let db = Db::in_memory().expect("db");
    let (doc, parent) = sample(r#"<style>.parent{--tone:#2248e8;--alias:var(--tone)}</style>
        <section class="parent"><div><b style="background:var(--alias)">Radio</b></div></section>"#);
    let child = doc.index().children(&parent)[0].clone();
    let exported = export(&db, &doc, Some(&child), Styling::Inline, None, Options::default()).expect("fragment");
    assert!(exported.code.contains("--alias:var(--tone)") && exported.code.contains("--tone:#2248e8"), "{}", exported.code);
    assert!(exported.warnings.contains(&FRAGMENT_CONTEXT));
    assert!(doc.element(&child).expect("child").styles.is_empty());
}

#[test]
fn react_keeps_nested_templates_slots_toggle_classes_and_animation_actions() {
    let db = Db::in_memory().expect("db");
    let agent = crate::Agent { session: "test".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, screenshots: &Default::default(), pages: &Default::default(), agent: &agent, presence: &Default::default() };
    let design = db.create("Component").expect("create").id;
    let call = |name, mut args: Value| {
        args["designId"] = json!(design);
        ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
    };
    for (symbol, code) in [
        ("Badge", r#"export function Badge() { return <b className="badge">Live</b> }"#),
        ("Station", r#"export function Station({children}: {children?: ReactNode}) { return <div><Badge /><i>{children}</i></div> }"#),
    ] {
        let revision = call("listComponents", json!({}))["revision"].clone();
        call("importComponent", json!({"symbol":symbol,"code":code,"expectedRevision":revision}));
    }
    let written = call("writeHtml", json!({"html":r#"<style>:root{--ink:blue;--note:red}
        .badge{color:var(--ink)}.slot:hover{color:var(--note)}.on{opacity:0.5}@keyframes reveal{to{opacity:1}}
        </style><section><Station><span class="slot">Studio</span></Station></section>"#}));
    let root = &written["rootIds"][0];
    call("setInteractions", json!({"nodeId":root,"interactions":[
        {"id":"a","trigger":{"kind":"click"},"action":{"kind":"toggleClass","class":"on","target":root}},
        {"id":"b","trigger":{"kind":"focus"},"action":{"kind":"playAnimation","name":"reveal","target":root}}
    ]}));
    let result = call("exportCode", json!({"rootId":root}));
    let code = result["code"].as_str().expect("module");
    for value in ["function Badge", "function Station", "Studio", ".badge{", ".slot:hover", "--ink:blue", "--note:red", ".on{", "@keyframes reveal"] {
        assert!(code.contains(value), "missing {value}");
    }
}

#[test]
fn html_embeds_only_explicit_licensed_faces_once_and_reports_substitutions() {
    let db = Db::in_memory().expect("db");
    let (doc, root) = sample(r#"<style>:root{--heading:Inter,sans-serif;--mono:'IBM Plex Mono',monospace}</style>
        <article><div style="font-family:var(--heading);font-weight:700">Night Shift</div>
        <b style="font-family:var(--heading);font-weight:900">Title</b>
        <div style="font-family:var(--mono);font-weight:500">RADIO HALL</div>
        <div style="font-family:Space Mono">Air</div>
        <div style="font-family:Definitely Missing Family, Inter">Fallback</div>
        <div style="font-family:Geist">Not licensed here</div></article>"#);
    let plain = export(&db, &doc, Some(&root), Styling::Inline, None, Options::default()).expect("plain");
    assert!(!plain.code.contains("@font-face"));
    assert!(plain.fonts.iter().all(|f| !f.embedded));
    let options = Options { embed_fonts: true, full_css: false };
    let packaged = export(&db, &doc, Some(&root), Styling::Inline, None, options).expect("packaged");
    assert_eq!(font_requirements(&doc, Some(&root), true).expect("preflight"), packaged.fonts);
    assert_eq!(packaged.code.matches("@font-face").count(), 3);
    assert_eq!(packaged.code.matches(sheet_render::fonts::WEB_FONT_LICENSE).count(), 1);
    assert!(packaged.code.contains("font-family:'Inter';font-weight:100 900"));
    assert!(packaged.code.contains("font-family:'IBM Plex Mono';font-weight:500"));
    assert!(!packaged.code.contains("src:local(") && !packaged.code.contains("url(http"));
    for tail in packaged.code.split("data:font/ttf;base64,").skip(1) {
        let data = sheet_db::b64::decode(tail.split_once(')').expect("font URL").0).expect("font bytes");
        assert!(sheet_render::fonts::WEB_FACES.iter().any(|face| face.data == data));
    }
    let title = packaged.fonts.iter().find(|f| f.weight == 700).expect("title");
    assert!(title.embedded && !title.fallback && title.rendered.contains(&"Inter 700".to_owned()), "{title:?}");
    let missing = packaged.fonts.iter().find(|f| f.family.contains("Definitely Missing")).expect("missing");
    assert!(!missing.embedded && missing.fallback && !missing.rendered.is_empty());
    assert!(packaged.warnings.iter().any(|w| w.contains("cannot be embedded")));
    assert!(export(&db, &doc, Some(&root), Styling::Inline, Some(Lang::Jsx), options).is_err());
    assert!(Options::from_args(&json!({"embedFonts":"yes"}), "html").is_err());
    assert!(Options::from_args(&json!({"fullCss":1}), "tsx").is_err());
}
