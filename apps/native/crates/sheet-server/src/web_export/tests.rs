use super::*;
use sheet_model::{Transaction, html::Target as HtmlTarget};

fn sample(html: &str) -> (Document, String) {
    let doc = Document::empty("d", "Export", 0.);
    let plan = doc.import_html(html, HtmlTarget::Append { parent: None }).expect("import");
    let doc = doc.apply(&Transaction::new("Fixture", plan.operations)).expect("apply").document;
    (doc, plan.roots[0].clone())
}

#[test]
fn design_materials_export_as_portable_css_without_mutating_authored_styles() {
    let db = Db::in_memory().expect("db");
    let (doc, _) = sample("<style>:root{--surface:liquid-glass}.card{-sheet-material:var(--surface)}</style>\
        <main class='card' style='width:320px;height:200px;background:white'>\
        <aside style='-sheet-material:vibrancy-sidebar dark;backdrop-filter:blur(8px) saturate(90%)'></aside>\
        <div class='card' style='-sheet-material:none'>Opaque</div></main>");
    let before = doc.to_json();
    for target in [Target::Html, Target::React(Lang::Jsx), Target::EffectUi] {
        let out = export(&db, &doc, None, Styling::Inline, target, Options::default()).expect("export");
        assert!(out.warnings.iter().any(|w| w.contains("refraction")));
        assert!(out.code.contains("blur(6px) saturate(1.35)"), "{}", out.code);
        assert!(out.code.contains("blur(8px) saturate(0.9)"), "{}", out.code);
        assert!(!out.code.contains("-sheet-material") && !out.code.contains("SheetMaterial"));
    }
    assert_eq!(doc.to_json(), before);
    assert!(doc.to_css().contains("-sheet-material"));
    assert!(doc.to_html().contains("-sheet-material"));
}

#[test]
fn design_materials_use_measured_container_sizes_and_keep_the_condition() {
    let db = Db::in_memory().expect("db");
    let (doc, _) = sample("<style>@container (min-width:300px){.panel{-sheet-material:vibrancy}}</style>\
        <main style='width:500px;container-type:inline-size'><nav class='panel'>Library</nav></main>");
    for target in [Target::Html, Target::React(Lang::Jsx)] {
        let out = export(&db, &doc, None, Styling::Inline, target, Options::default()).expect("export");
        assert!(out.code.contains("@container (min-width:300px)") && out.code.contains("blur(28px) saturate(1.65)"), "{}", out.code);
        assert!(!out.code.contains("-sheet-material"));
    }
    let mut play = doc;
    assert!(materials::for_browser(&mut play, None));
    let page = play.preview_page("test");
    assert!(page.contains("@container") && page.contains("blur(28px) saturate(1.65)"), "{page}");
    let panel = play.nodes.values().filter_map(Node::as_element).find(|e| e.tag == "nav").expect("panel");
    let styled = sheet_render::lay_out(&play, &None, &sheet_render::Images::default()).0;
    assert_eq!(styled.nodes[styled.by_id[&panel.id]].style.backdrop_blur(), 28.);
}

#[test]
fn design_material_rules_can_activate_switch_and_clear_after_export() {
    use sheet_css::{Env, StyledTree, cascade::DynamicState};
    let (mut doc, id) = sample("<style>.panel:hover{-sheet-material:liquid-glass}\
        @media (max-width:500px){.panel{-sheet-material:vibrancy-sidebar dark}.panel:hover{-sheet-material:none}}\
        @container (max-width:210px){.tray{-sheet-material:vibrancy-popover}}\
        </style><main style='container-type:inline-size;width:500px'><nav class='panel'>Edit</nav><div class='tray'>Share</div></main>");
    let db = Db::in_memory().expect("db");
    for target in [Target::Html, Target::React(Lang::Jsx), Target::React(Lang::Tsx), Target::EffectUi] {
        let out = export(&db, &doc, None, Styling::Inline, target, Options::default()).expect("export");
        for token in [".panel:hover", "@media (max-width:500px)", "@container (max-width:210px)", "blur(6px) saturate(1.35)", "blur(36px) saturate(1.8)", "blur(22px) saturate(1.5)"] {
            assert!(out.code.contains(token), "missing {token} in {}", out.code);
        }
        assert!(!out.code.contains("-sheet-material"));
    }
    assert!(materials::for_browser(&mut doc, None));
    let find = |tag: &str| doc.nodes.values().filter_map(Node::as_element).find(|e| e.tag == tag).expect("layer").id.clone();
    let nav = find("nav");
    let tray = find("div");
    let style = |target: &str, width, container, hover: bool| {
        let state = DynamicState { hovered: hover.then_some(target), ..Default::default() };
        let sizes = [(id.clone(), (container, 80.))].into();
        let tree = StyledTree::build_live(&doc, &doc.roots, Env { viewport: (width, 800.) }, &sizes, state);
        let style = &tree.nodes[tree.by_id[target]].style;
        (style.backdrop_blur(), style.background_color.is_visible(), !style.shadows().is_empty())
    };
    assert_eq!(style(&nav, 820., 500., false), (0., false, false));
    assert_eq!(style(&nav, 820., 500., true), (6., true, true));
    assert_eq!(style(&nav, 375., 500., false), (36., true, false));
    assert_eq!(style(&nav, 375., 500., true), (0., false, false));
    assert_eq!(style(&tray, 820., 500., false), (0., false, false));
    assert_eq!(style(&tray, 820., 200., false), (22., true, false));
}

#[test]
fn design_materials_activated_on_hover_apply_to_existing_fills_and_filters() {
    use sheet_css::{Env, StyledTree, cascade::DynamicState};
    let (mut doc, _) = sample("<style>.photo{background:white;backdrop-filter:blur(13px)}\
        .photo:hover, .item:hover{-sheet-material:var(--panel)}\
        .tools:hover{-sheet-material:liquid-glass;backdrop-filter:blur(8px);background:white}\
        </style><main style='--panel:vibrancy'><div class='photo'></div>\
        <nav class='item' style='--panel:vibrancy-sidebar;background:white;backdrop-filter:blur(7px)'></nav>\
        <aside class='tools'></aside></main>");
    let original = doc.clone();
    assert!(materials::for_browser(&mut doc, None));
    for (tag, filter) in [("div", "blur(13px) saturate(1.65)"), ("nav", "blur(7px) saturate(1.8)"), ("aside", "blur(8px) saturate(1.35)")] {
        let id = &doc.nodes.values().filter_map(Node::as_element).find(|e| e.tag == tag).expect("layer").id;
        for hover in [false, true] {
            let style = |doc: &Document| {
                let state = DynamicState { hovered: hover.then_some(id.as_str()), ..Default::default() };
                let tree = StyledTree::build_live(doc, &doc.roots, Env { viewport: (800., 500.) }, &Default::default(), state);
                tree.nodes[tree.by_id[id]].style.clone()
            };
            let (native, browser) = (style(&original), style(&doc));
            let color = |s: &sheet_css::ComputedStyle| s.box_color().map(|c| c.to_hex());
            assert_eq!(color(&browser), color(&native), "{tag}, hover={hover}");
            let filters = |s: &sheet_css::ComputedStyle| s.effects.as_ref().map(|fx| fx.backdrop_css()).unwrap_or_else(|| "none".into());
            assert_eq!(filters(&browser), filters(&native), "{tag}, hover={hover}");
            if hover { assert_eq!(filters(&browser), filter); }
        }
    }
}

#[test]
fn design_materials_filter_pseudo_elements_from_fallback_selectors() {
    use sheet_css::{Env, StyledTree, cascade::DynamicState};
    let (mut doc, id) = sample("<style>.card:hover, ::before{-sheet-material:liquid-glass}</style>\
        <div class='card' style='backdrop-filter:blur(8px)'></div>");
    let original = doc.clone();
    assert!(materials::for_browser(&mut doc, None));
    let css = doc.to_css();
    assert!(!css.contains("::before:where("), "{css}");
    assert!(!css.contains(":where(.card:hover, ::before)"), "{css}");
    for hover in [false, true] {
        let style = |doc: &Document| {
            let state = DynamicState { hovered: hover.then_some(id.as_str()), ..Default::default() };
            let tree = StyledTree::build_live(doc, &doc.roots, Env { viewport: (800., 500.) }, &Default::default(), state);
            tree.nodes[tree.by_id[&id]].style.clone()
        };
        let (native, browser) = (style(&original), style(&doc));
        let filters = |s: &sheet_css::ComputedStyle| s.effects.as_ref().map(|fx| fx.backdrop_css()).unwrap_or_else(|| "none".into());
        assert_eq!(filters(&browser), filters(&native), "hover={hover}");
        if hover { assert_eq!(filters(&browser), "blur(8px) saturate(1.35)"); }
    }

    let (mut react_doc, _) = sample("<style>.bar, ::before{-sheet-material:vibrancy-sidebar!important}</style>\
        <main><nav class='bar' style='-sheet-material:liquid-glass!important'></nav><div class='bar'></div></main>");
    assert!(materials::project(&mut react_doc, None, true));
    let react_css = react_doc.to_css();
    assert!(!react_css.contains("::before:where("), "{react_css}");
}

#[test]
fn design_materials_reserve_undefined_custom_properties_in_fallbacks() {
    let (mut doc, _) = sample("<main style='-sheet-material:vibrancy'><nav style='background:var(--ui-surface-tint,red)'></nav></main>");
    assert!(materials::for_browser(&mut doc, None));
    let tree = sheet_render::style_page(&doc, &doc.roots, (800., 600.));
    let child = tree.nodes.iter().find(|node| node.tag() == Some("nav")).expect("nav");
    assert_eq!(child.style.background_color.to_hex(), "#ff0000");
}

#[test]
fn design_materials_bind_inline_fill_for_hover_without_active() {
    use sheet_css::{Env, StyledTree, cascade::DynamicState};
    let (mut doc, id) = sample("<style>.card:hover:not(:active){-sheet-material:vibrancy}</style>\
        <nav class='card' style='background:white'></nav>");
    assert!(materials::for_browser(&mut doc, None));
    for pressed in [false, true] {
        let state = DynamicState { hovered: Some(&id), active: pressed.then_some(id.as_str()), ..Default::default() };
        let tree = StyledTree::build_live(&doc, &doc.roots, Env { viewport: (800., 600.) }, &Default::default(), state);
        let panel = &tree.nodes[tree.by_id[&id]].style;
        assert_eq!(panel.backdrop_blur(), if pressed { 0. } else { 28. });
        assert_eq!(panel.background_color.a == 1., pressed);
    }
}

#[test]
fn design_materials_follow_responsive_preset_variables_and_inline_precedence() {
    let (mut doc, _) = sample("<style>:root{--surface:vibrancy} .panel{-sheet-material:var(--surface)}\
        @media (max-width:500px){:root{--surface:liquid-glass}.local{--surface:liquid-glass;-sheet-material:var(--surface)}}\
        @media (max-width:350px){:root{--surface:none}}</style>\
        <main><nav class='panel' style='background:white'></nav><div class='local' style='--surface:vibrancy-sidebar'></div>\
        <aside style='-sheet-material:var(--surface);backdrop-filter:blur(11px)'></aside></main>");
    let original = doc.clone();
    assert!(materials::for_browser(&mut doc, None));
    for width in [820., 375., 320.] {
        let style = |doc: &Document| sheet_render::style_page(doc, &doc.roots, (width, 500.));
        let (canvas, browser) = (style(&original), style(&doc));
        for tag in ["nav", "div", "aside"] {
            let node = |tree: &sheet_css::StyledTree| tree.nodes.iter().find(|n| n.tag() == Some(tag)).expect("panel").style.clone();
            let (native, exported) = (node(&canvas), node(&browser));
            let filter = |s: &sheet_css::ComputedStyle| s.effects.as_ref().map(|fx| fx.backdrop_css()).unwrap_or_default();
            assert_eq!(filter(&exported), filter(&native), "{width} {tag}");
            assert_eq!(exported.box_color().map(|c| c.to_hex()), native.box_color().map(|c| c.to_hex()), "{width} {tag}");
            assert_eq!(!exported.shadows().is_empty(), native.material().is_some_and(|m| m.kind.glass()), "{width} {tag}");
        }
    }
}

#[test]
fn design_materials_use_the_winning_fill_and_filter_in_alternate_states() {
    for filter in ["backdrop-filter", "-webkit-backdrop-filter"] {
        for (first, last) in [
            (".card:hover{-sheet-material:liquid-glass;background-color:red;FILTER:blur(4px)}", ".card.active{background-color:blue;FILTER:blur(13px)}"),
            (".card:hover,#panel:focus{-sheet-material:liquid-glass;background:red;FILTER:blur(4px)}", ".card.active{background:blue;FILTER:blur(13px)}"),
            (".card.active{background-color:blue;FILTER:blur(13px)}", ".card:hover{-sheet-material:liquid-glass;background-color:red;FILTER:blur(4px)}"),
            ("#panel{background:blue;FILTER:blur(13px)}", ".card:hover{-sheet-material:liquid-glass;background:red;FILTER:blur(4px)}"),
            (".card:hover{-sheet-material:liquid-glass;background:red;FILTER:blur(4px)}", ".card{background:blue;FILTER:blur(13px)}"),
            ("#panel{background:blue;FILTER:blur(13px)}", ".card:hover{-sheet-material:liquid-glass;background:red!important;FILTER:blur(4px)!important}"),
        ] {
            let css = format!("{first}{last}").replace("FILTER", filter);
            assert_material_projection(&format!("<style>{css}</style><nav id='panel' class='card active'></nav>"));
        }
    }
}

#[test]
fn design_materials_respect_local_custom_property_precedence_in_alternate_paint() {
    assert_material_projection("<style>nav:hover{--fill:red;--sigma:4px;-sheet-material:liquid-glass;\
        background:var(--fill);backdrop-filter:blur(var(--sigma))}</style>\
        <nav style='--fill:blue;--sigma:13px'></nav>");
}

#[test]
fn design_materials_keep_inherited_color_and_relative_units_for_tokens() {
    assert_material_projection("<style>:root{font-size:20px}@media (max-width:500px){nav{--p:liquid-glass}}</style>\
        <main style='color:red;--p:vibrancy;font-size:30px'>\
        <nav style='background:currentColor;-sheet-material:var(--p);backdrop-filter:blur(.5em)'></nav>\
        <nav style='color:inherit;font-size:150%;background:currentColor;-sheet-material:var(--p);backdrop-filter:blur(1em)'></nav>\
        <nav style='-sheet-material:var(--p);backdrop-filter:blur(1rem)'></nav></main>");
}

#[test]
fn design_materials_resolve_embedded_tokens_in_rules_aliases_and_inline_styles() {
    assert_material_projection("<style>:root{--surface:vibrancy;--tone:dark;--panel:liquid-glass var(--tone)}\
        @media (max-width:500px){:root{--tone:light;--surface:vibrancy-sidebar}}\
        .a{-sheet-material:var(--panel)}.b:hover{-sheet-material:liquid-glass var(--tone)}\
        .c{-sheet-material:var(--surface) var(--tone,dark)}</style>\
        <main><nav class='a'></nav><nav class='b'></nav><nav class='c'></nav>\
        <nav style='-sheet-material:liquid-glass var(--tone)'></nav>\
        <nav style='-sheet-material:var(--optional,) var(--surface) var(--tone)'></nav>\
        <nav style='-sheet-material:var(--missing,vibrancy-popover) var(--other,dark)'></nav></main>");
}

#[test]
fn design_materials_resolve_inherited_aliases_in_each_consumers_scope() {
    assert_material_projection("<style>:root{--kind:vibrancy;--panel:var(--kind) var(--tone)}\
        nav{-sheet-material:var(--panel,liquid-glass-clear);--tone:light}\
        nav:hover{--tone:dark}@media(max-width:500px){nav{--kind:vibrancy-sidebar}}</style>\
        <main><nav></nav><nav style='--kind:liquid-glass;--tone:dark'></nav></main>");
}

#[test]
fn design_materials_distinguish_invalid_tokens_from_missing_tokens() {
    assert_material_projection("<style>nav{-sheet-material:var(--p,vibrancy);background:salmon;backdrop-filter:blur(11px)}\
        @media (max-width:500px){.local{--p:banana}}</style><main><nav class='local'></nav>\
        <nav style='--p:initial'></nav><nav style='--p:banana'></nav><nav style='--p:none'></nav>\
        <nav style='--p:var(--missing)'></nav><nav style='--p:var(--missing,banana)'></nav>\
        <nav style='--p:liquid-glass invalid'></nav></main>");
}

// Compare the projected browser CSS with an independently cascaded original
// at both sides of the breakpoint, including rules inactive at export.
fn assert_material_projection(markup: &str) {
    let (source, _) = sample(markup);
    let ids = source.nodes.values().filter_map(Node::as_element).filter(|e| e.tag == "nav").map(|e| &e.id).collect::<Vec<_>>();
    assert!(!ids.is_empty());
    for react in [false, true] {
        let mut projected = source.clone();
        assert!(materials::project(&mut projected, None, react));
        for width in [820., 375.] {
            for id in &ids {
                for hover in [false, true] {
                    let state = sheet_css::cascade::DynamicState { hovered: hover.then_some(id.as_str()), ..Default::default() };
                    let paint = |doc: &Document| {
                        let env = sheet_css::Env { viewport: (width, 500.) };
                        let tree = sheet_css::StyledTree::build_live(doc, &doc.roots, env, &Default::default(), state);
                        let s = &tree.nodes[tree.by_id[*id]].style;
                        let tint = s.box_color().map(|c| c.to_hex());
                        let filter = s.effects.as_ref().map(|fx| fx.backdrop_css()).unwrap_or_default();
                        let rim = s.material().is_some_and(|m| m.kind.glass()) || !s.shadows().is_empty();
                        (tint, filter, rim)
                    };
                    assert_eq!(paint(&projected), paint(&source), "react={react}, width={width}, hover={hover}, {markup}");
                }
            }
        }
    }
}

#[test]
fn design_materials_share_token_definitions_across_dynamic_consumers() {
    let rules = (0..50).map(|i| {
        let value = if i % 2 == 0 { "vibrancy" } else { "liquid-glass" };
        format!(".mode{i}{{--preset:{value}}}")
    }).collect::<String>();
    let panels = (0..200).map(|i| format!("<nav style='background:#{i:02x}4455'></nav>")).collect::<String>();
    let (doc, root) = sample(&format!("<style>{rules}nav{{-sheet-material:var(--preset)}}</style><main class='mode0'>{panels}</main>"));
    let mut doc = doc.apply(&Transaction::new("Change theme", vec![sheet_model::Operation::InteractionAdd {
        id: root.clone(),
        interaction: serde_json::from_value(json!({"id":"toggle","trigger":{"kind":"click"},
            "action":{"kind":"toggleClass","class":"mode49","target":root}})).expect("interaction"),
    }])).expect("toggle").document;
    assert!(materials::for_browser(&mut doc, None));
    let defs = doc.stylesheets.values().flat_map(|s| s.rules.values()).filter(|r| r.selector.starts_with(".mode"));
    let sizes = defs.map(|r| r.declarations.len()).collect::<Vec<_>>();
    assert_eq!(sizes.len(), 50);
    assert!(sizes.iter().all(|n| *n <= 5), "per-definition output grew with the number of panels: {sizes:?}");
    for (classes, blur) in [("mode0", 28.), ("mode0 mode49", 6.)] {
        let Some(Node::Element(main)) = doc.nodes.get_mut(&root) else { panic!("root") };
        main.attributes.insert("class".into(), classes.into());
        let tree = sheet_render::style_page(&doc, &doc.roots, (800., 500.));
        let panels = tree.nodes.iter().filter(|n| n.tag() == Some("nav"));
        let tints = panels.map(|n| {
            assert_eq!(n.style.backdrop_blur(), blur);
            n.style.background_color.to_hex()
        }).collect::<HashSet<_>>();
        assert!(tints.len() > 70, "panels lost their individual tints");
    }
}

#[test]
fn design_materials_keep_local_preset_values_local_on_repeated_panels() {
    for inline in [true, false] {
        let mut css = String::new();
        let mut rows = String::new();
        for i in 0..32 {
            let attr = if inline { "style='--preset:vibrancy'".into() } else {
                css.push_str(&format!(".c{i}{{--preset:vibrancy}}"));
                format!("class='c{i}'")
            };
            rows.push_str(&format!("<div {attr}><nav class='panel' style='background:#{i:02x}4455'></nav></div>"));
        }
        let (mut doc, _) = sample(&format!("<style>{css}.panel{{-sheet-material:var(--preset)}}\
            @media(max-width:500px){{.panel{{--preset:liquid-glass}}}}</style><main>{rows}</main>"));
        assert!(materials::for_browser(&mut doc, None));
        for (width, blur) in [(800., 28.), (375., 6.)] {
            let tree = sheet_render::style_page(&doc, &doc.roots, (width, 500.));
            let panels = tree.nodes.iter().filter(|n| n.tag() == Some("nav"));
            assert_eq!(panels.filter(|n| n.style.backdrop_blur() == blur).count(), 32);
        }
        let assignments = doc.to_html().matches("blur(28px)").count();
        assert!(assignments <= 64, "32 local tokens produced {assignments} filter values");
    }
}

#[test]
fn design_materials_restore_inline_paint_when_an_important_media_rule_stops_matching() {
    let (mut doc, id) = sample("<style>@media(min-width:600px){.panel{-sheet-material:none!important}}</style>\
        <nav class='panel' style='-sheet-material:liquid-glass'></nav>");
    assert!(materials::for_browser(&mut doc, None));
    for (width, blur) in [(900., 0.), (375., 6.)] {
        let tree = sheet_render::style_page(&doc, &doc.roots, (width, 500.));
        let s = &tree.nodes[tree.by_id[&id]].style;
        assert_eq!(s.backdrop_blur(), blur);
        assert_eq!(s.background_color.is_visible(), blur > 0.);
    }
}

#[test]
fn design_materials_follow_scoped_aliases_resets_and_fallbacks() {
    let (mut doc, _) = sample("<style>.host{--panel:var(--preset,vibrancy-popover)}\
        .host:hover{--preset:liquid-glass}.host:active{--preset:none}\
        nav{-sheet-material:var(--panel,vibrancy-sidebar) dark}</style>\
        <main class='host'><nav style='background:#654321'>Tools</nav></main>");
    let id = doc.nodes.values().filter_map(Node::as_element).find(|e| e.tag == "nav").expect("panel").id.clone();
    let original = doc.clone();
    assert!(materials::for_browser(&mut doc, None));
    for (hover, active, expected) in [(false, false, 22.), (true, false, 6.), (true, true, 0.)] {
        let state = sheet_css::cascade::DynamicState {
            hovered: hover.then_some(id.as_str()), active: active.then_some(id.as_str()), ..Default::default()
        };
        let paint = |doc: &Document| {
            let env = sheet_css::Env { viewport: (800., 500.) };
            let tree = sheet_css::StyledTree::build_live(doc, &doc.roots, env, &Default::default(), state);
            let s = &tree.nodes[tree.by_id[&id]].style;
            (s.backdrop_blur(), s.box_color().map(|c| c.to_hex()))
        };
        assert_eq!(paint(&original).0, expected);
        assert_eq!(paint(&doc), paint(&original));
    }
}

#[test]
fn design_materials_keep_inline_importance_in_css_for_react() {
    let (doc, id) = sample("<style>#tools.bar,.bar{-sheet-material:vibrancy-sidebar!important;color:blue!important}\
        #sidebar{--preset:liquid-glass!important}</style>\
        <nav id='tools' class='bar' style='-sheet-material:liquid-glass!important'>Tools</nav><div class='bar'>Sibling</div>\
        <aside id='sidebar' style='--preset:vibrancy-popover!important;-sheet-material:var(--preset)!important'>Sidebar</aside>");
    let db = Db::in_memory().expect("db");
    let code = |target| export(&db, &doc, None, Styling::Inline, target, Options::default()).expect("export").code;
    let html = code(Target::Html);
    let inline = html.split_once("<nav ").expect("nav").1.split_once('>').expect("tag").0;
    assert!(inline.contains("blur(6px) saturate(1.35) !important"), "{inline}");
    for lang in [Lang::Jsx, Lang::Tsx] {
        let react = code(Target::React(lang));
        for tag in ["<nav ", "<aside "] {
            let inline = react.split_once(tag).expect("element").1.split_once('>').expect("tag").0;
            assert!(!inline.contains("!important"), "{inline}");
        }
        assert!(react.contains("blur(6px) saturate(1.35) !important"), "{react}");
    }
    let mut exported = doc.clone();
    assert!(materials::project(&mut exported, None, true));
    let tree = sheet_render::style_page(&exported, &exported.roots, (800., 500.));
    let panel = &tree.nodes[tree.by_id[&id]].style;
    assert_eq!(panel.backdrop_blur(), 6.);
    assert_eq!(panel.color.to_hex(), "#0000ff");
    let sibling = &tree.nodes[tree.by_id[&exported.roots[1]]].style;
    assert_eq!(sibling.backdrop_blur(), 36.);
    let variable = &tree.nodes[tree.by_id[&exported.roots[2]]].style;
    assert_eq!(variable.backdrop_blur(), 22.);
}

#[test]
fn design_material_none_restores_the_authored_fill_filter_and_shadow() {
    use sheet_css::{Env, StyledTree, cascade::DynamicState};
    let (mut doc, id) = sample("<style>.panel{-sheet-material:liquid-glass;background:#ee4411;backdrop-filter:blur(8px)}\
        .panel:hover{-sheet-material:none}</style><nav class='panel'>Edit</nav>");
    materials::for_browser(&mut doc, None);
    for hover in [false, true] {
        let state = DynamicState { hovered: hover.then_some(id.as_str()), ..Default::default() };
        let tree = StyledTree::build_live(&doc, &doc.roots, Env { viewport: (800., 500.) }, &Default::default(), state);
        let s = &tree.nodes[tree.by_id[&id]].style;
        let filter = s.effects.as_ref().expect("filter").backdrop_css();
        assert_eq!(s.shadows().is_empty(), hover);
        if hover {
            assert_eq!(s.background_color.to_hex(), "#ee4411");
            assert_eq!(filter, "blur(8px)");
        } else {
            assert!(s.background_color.a < 1.);
            assert_eq!(filter, "blur(8px) saturate(1.35)");
        }
    }
}

#[test]
fn design_materials_keep_hover_and_media_filters_fills_and_shadows_live() {
    use sheet_css::{Env, StyledTree, cascade::DynamicState};
    let (mut doc, id) = sample("<style>.panel{-sheet-material:liquid-glass;backdrop-filter:blur(6px);background:white}\
        .panel:hover{backdrop-filter:blur(20px);background-color:red;box-shadow:none}\
        @media (max-width:480px){.panel{backdrop-filter:brightness(2) blur(4px) saturate(1);background:blue;box-shadow:none}}\
        </style><nav class='panel' data-ui-surface='authored' style='width:260px;height:60px'>Explore</nav>");
    let db = Db::in_memory().expect("db");
    for target in [Target::Html, Target::React(Lang::Jsx), Target::EffectUi] {
        let out = export(&db, &doc, None, Styling::Inline, target, Options::default()).expect("export");
        for expected in [".panel:hover", "blur(20px)", "@media", "brightness(2) blur(4px) saturate(1)", "blur(6px) saturate(1.35)"] {
            assert!(out.code.contains(expected), "missing {expected} in {}", out.code);
        }
    }
    materials::for_browser(&mut doc, None);
    assert_eq!(doc.element(&id).expect("panel").attributes["data-ui-surface"], "authored");
    let inline = &doc.element(&id).expect("panel").styles;
    for name in ["backdrop-filter", "-webkit-backdrop-filter", "background-color", "box-shadow"] {
        assert!(!inline.contains_key(name), "an inline {name} would defeat state selectors");
    }
    let style = |width, hover: bool| {
        let state = DynamicState { hovered: hover.then_some(id.as_str()), ..Default::default() };
        let tree = StyledTree::build_live(&doc, &doc.roots, Env { viewport: (width, 800.) }, &Default::default(), state);
        tree.nodes[tree.by_id[&id]].style.clone()
    };
    let rest = style(820., false);
    let filter = |s: &sheet_css::ComputedStyle| s.effects.as_ref().expect("filter").backdrop_css();
    assert_eq!(filter(&rest), "blur(6px) saturate(1.35)", "{}", doc.to_css());
    assert!((0.1..0.9).contains(&rest.background_color.a) && !rest.shadows().is_empty(), "{}", doc.to_css());
    let hovered = style(820., true);
    assert_eq!(filter(&hovered), "blur(20px)");
    assert_eq!(hovered.background_color.to_hex(), "#ff0000");
    assert!(hovered.shadows().is_empty());
    let narrow = style(350., false);
    assert_eq!(filter(&narrow), "brightness(2) blur(4px) saturate(1)");
    assert_eq!(narrow.background_color.to_hex(), "#0000ff");
    assert!(narrow.shadows().is_empty());
}

#[test]
fn design_materials_tint_and_saturate_fill_only_and_blur_only_component_overrides() {
    check_material_overrides(r#"export function Toolbar() { return <nav className="bar">Edit</nav> }"#,
        "<style>.bar{-sheet-material:liquid-glass}</style>");
}

#[test]
fn design_materials_project_instance_edits_over_an_inline_template_material() {
    check_material_overrides(r#"export function Toolbar() { return <nav style={{ "-sheet-material": "liquid-glass" }}>Edit</nav> }"#, "");
}

fn check_material_overrides(code: &str, css: &str) {
    let db = Db::in_memory().expect("db");
    let (design, call) = mcp(&db);
    let revision = call("listComponents", json!({}))["revision"].clone();
    call("importComponent", json!({"symbol":"Toolbar","expectedRevision":revision,"code":code}));
    call("writeHtml", json!({"html":format!("{css}<main><Toolbar /><Toolbar /></main>")}));
    let doc = db.get(&design).expect("design").document;
    let instance = doc.instances.values().find(|i| doc.template_owner(&i.root_id).is_none()).expect("instance");
    for (name, value) in [("background-color", "red"), ("backdrop-filter", "blur(13px)"), ("-webkit-backdrop-filter", "blur(13px)")] {
        let properties = [(name.into(), Some(value.into()))].into();
        let edited = doc.apply(&Transaction::new("Custom panel", vec![sheet_model::Operation::InstanceSetOverride {
            instance_id: instance.id.clone(), id: instance.root_id.clone(),
            value: if name == "background-color" { Override::Attributes { attributes: Default::default(), properties } }
                else { Override::CustomProperties { properties } },
        }])).expect("override").document;
        let styled = sheet_render::style_page(&edited, &edited.roots, (800., 600.));
        let style = &styled.nodes[styled.by_id[&instance.root_id]].style;
        let expected = if name == "background-color" { style.box_color().expect("tint").to_hex() }
            else { "blur(13px) saturate(1.35)".into() };
        for target in [Target::Html, Target::React(Lang::Jsx), Target::React(Lang::Tsx)] {
            let out = export(&db, &edited, None, Styling::Inline, target, Options::default()).expect("export");
            assert!(out.code.contains(&expected), "missing {expected} for {name} in {}", out.code);
            assert!(!out.code.contains("\"red\"") && !out.code.contains("background-color:red"));
        }
    }
}

#[test]
fn design_materials_export_scoped_component_instances_without_an_existing_override() {
    let db = Db::in_memory().expect("db");
    let (design, call) = mcp(&db);
    let revision = call("listComponents", json!({}))["revision"].clone();
    call("importComponent", json!({"symbol":"Toolbar","expectedRevision":revision,
        "code":r#"export function Toolbar() { return <nav className="bar" style={{ backgroundColor: "white", backdropFilter: "blur(4px)" }}>Edit</nav> }"#}));
    call("writeHtml", json!({"html":"<style>.scope .bar{-sheet-material:liquid-glass}</style><main><div class='scope'><Toolbar /></div><Toolbar /></main>"}));
    let doc = db.get(&design).expect("design").document;
    assert!(doc.instances.values().all(|i| i.overrides.is_empty()));
    let html = export(&db, &doc, None, Styling::Inline, Target::Html, Options::default()).expect("HTML");
    let marker = html.code.split_once("data-ui-surface=\"").expect("live qualifier").1.split('"').next().expect("name");
    for lang in [Lang::Jsx, Lang::Tsx] {
        let out = export(&db, &doc, None, Styling::Inline, Target::React(lang), Options::default()).expect("React");
        assert_eq!(out.code.matches(&format!("\"data-ui-surface\": \"{marker}\"")).count(), 1, "{}", out.code);
        assert!(out.code.contains("\"backgroundColor\": \"var(") && out.code.contains("\"backdropFilter\": \"var("), "{}", out.code);
    }
}

#[test]
fn design_materials_keep_component_instance_overrides_in_browser_code() {
    let db = Db::in_memory().expect("db");
    let (design, call) = mcp(&db);
    let revision = call("listComponents", json!({}))["revision"].clone();
    call("importComponent", json!({"symbol":"Toolbar","expectedRevision":revision,
        "code":r#"export function Toolbar() { return <nav className="bar">Edit</nav> }"#}));
    call("writeHtml", json!({"html":"<style>.bar{-sheet-material:liquid-glass}</style><main><Toolbar /><Toolbar /></main>"}));
    let doc = db.get(&design).expect("design").document;
    let instance = doc.instances.values().find(|i| doc.template_owner(&i.root_id).is_none()).expect("instance");
    let update = |material: &str| doc.apply(&Transaction::new("Panel", vec![sheet_model::Operation::InstanceSetOverride {
        instance_id: instance.id.clone(), id: instance.root_id.clone(),
        value: sheet_model::Override::CustomProperties { properties: [
            ("-sheet-material".into(), Some(material.into())),
        ].into() },
    }])).expect("override").document;
    let dark = update("vibrancy dark");
    for target in [Target::Html, Target::React(Lang::Jsx)] {
        let out = export(&db, &dark, None, Styling::Inline, target, Options::default()).expect("export");
        assert!(out.code.contains("blur(6px) saturate(1.35)"), "{}", out.code);
        assert!(out.code.contains("blur(28px) saturate(1.65)"), "{}", out.code);
        assert!(!out.code.contains("-sheet-material") && !out.code.contains("SheetMaterial"));
    }
    let none = update("none");
    let html = export(&db, &none, None, Styling::Inline, Target::Html, Options::default()).expect("HTML");
    assert_eq!(html.code.matches("data-ui-surface=\"").count(), 1, "{}", html.code);
    let jsx = export(&db, &none, None, Styling::Inline, Target::React(Lang::Jsx), Options::default()).expect("JSX");
    assert!(jsx.code.contains("\"data-ui-surface\": undefined"), "{}", jsx.code);
}

#[test]
fn a_single_frame_uses_the_viewport_for_both_page_and_selection_exports() {
    let db = Db::in_memory().expect("db");
    let (doc, frame) = sample(r#"<div style="position:absolute;left:80px;top:80px;width:1440px;height:900px;overflow:hidden">
        <main style="width:100%;height:100%"><article style="position:absolute;left:17px;top:23px;width:320px">Card</article></main>
    </div>"#);
    let before = doc.to_json();
    for styling in [Styling::Inline, Styling::Tailwind] {
        for target in [Target::Html, Target::React(Lang::Jsx), Target::React(Lang::Tsx), Target::EffectUi] {
            for root in [None, Some(frame.as_str())] {
                let file = code(&db, &doc, root, styling, target).expect("export");
                for offset in ["80px", "1440px", "900px", "left-20", "top-20"] {
                    assert!(!file.contains(offset), "{file}");
                }
                assert!(file.contains("margin:0"), "{file}");
                let full_width = match (styling, target) {
                    (Styling::Tailwind, _) => "w-full",
                    (_, Target::Html) => "width:100%",
                    (_, _) => "width: \"100%\"",
                };
                assert_eq!(file.matches(full_width).count(), 2, "{file}");
                assert!(file.contains("relative") && file.contains("100dvh"), "{file}");
                assert!(file.contains("absolute") && file.contains("17px") && file.contains("23px"), "{file}");
            }
        }
    }
    assert_eq!(doc.to_json(), before);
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
    for target in [Target::Html, Target::React(Lang::Jsx), Target::EffectUi] {
        let content = code(&db, &doc, Some(&root), Styling::Inline, target).expect("portable");
        assert!(content.contains("Visible"));
        assert!(!content.contains("Private"));
        assert!(code(&db, &doc, Some(&child), Styling::Inline, target).is_err());
    }
}

#[test]
fn small_frame_stays_small_after_adding_a_catalog_of_unrelated_styles() {
    let db = Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "test".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, screenshots: &Default::default(), pages: &Default::default(), agent: &agent, presence: &Default::default() };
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
    for target in [Target::Html, Target::React(Lang::Jsx), Target::EffectUi] {
        let export = export(&db, &doc, Some(&root), Styling::Inline, target, Options::default()).expect("export");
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
    let exported = export(&db, &doc, Some(&child), Styling::Inline, Target::Html, Options::default()).expect("fragment");
    assert!(exported.code.contains("--alias:var(--tone)") && exported.code.contains("--tone:#2248e8"), "{}", exported.code);
    assert!(exported.warnings.contains(&FRAGMENT_CONTEXT));
    assert!(doc.element(&child).expect("child").styles.is_empty());
}

#[test]
fn react_keeps_nested_templates_slots_toggle_classes_and_animation_actions() {
    let db = Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "test".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, screenshots: &Default::default(), pages: &Default::default(), agent: &agent, presence: &Default::default() };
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

fn mcp(db: &Db) -> (String, impl Fn(&str, Value) -> Value + '_) {
    let design = db.create("Component").expect("create").id;
    let id = design.clone();
    let call = move |name: &str, mut args: Value| {
        let agent = crate::Agent { chat: None, session: "test".into(), kind: crate::AgentKind::Other, name: "Test".into() };
        let ctx = crate::tools::Ctx { db, addr: None, screenshots: &Default::default(), pages: &Default::default(), agent: &agent, presence: &Default::default() };
        args["designId"] = json!(id);
        ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
    };
    (design, call)
}

#[test]
fn a_standalone_card_fills_the_page_without_resizing_the_component_definition() {
    let db = Db::in_memory().expect("db");
    let (_, call) = mcp(&db);
    call("importComponent", json!({"symbol":"Card","expectedRevision":0,
        "code":r#"export function Card({title = "Welcome"}) { return <article style={{width:320, height:180}}>{title}</article> }"#}));
    let written = call("writeHtml", json!({"html":r#"<Card title="Balance" style="position:absolute;left:87px;top:93px;color:red"/>"#}));
    let root = &written["rootIds"][0];
    for format in ["react", "tailwind"] {
        let result = call("exportCode", json!({"format":format, "rootId":root}));
        let file = result["code"].as_str().expect("code");
        let (definition, usage) = file.split_once("export default").expect("module");
        assert!(definition.contains("function Card(") && !definition.contains("100dvh"), "{file}");
        assert!(usage.contains("<Card") && usage.contains("Balance") && usage.contains("red"), "{file}");
        assert!(!usage.contains("87px") && !usage.contains("93px") && usage.contains("100dvh"), "{file}");
    }
}

#[test]
fn a_resized_component_keeps_its_size_and_responsive_css_on_export() {
    let db = Db::in_memory().expect("db");
    let (design, call) = mcp(&db);
    call("importComponent", json!({"symbol":"Card","expectedRevision":0,
        "code":r#"export function Card({title = "Welcome"}) { return <article style={{width:320, height:180}}><span className="detail">{title}</span></article> }"#}));
    let written = call("writeHtml", json!({"html":r#"<style>@container (max-height:120px){.detail{display:none}}@container (min-width:500px){.detail{font-size:24px}}</style>
        <Card title="Morning" style="position:absolute;left:87px;top:93px;width:347px;height:91px;container-type:size;overflow:hidden"/>"#}));
    let root = written["rootIds"][0].as_str().expect("instance");
    let (_, doc) = db.current_design(&design).expect("design");
    let before = doc.to_json();
    for target in [Target::Html, Target::React(Lang::Jsx), Target::React(Lang::Tsx), Target::EffectUi] {
        for styling in [Styling::Inline, Styling::Tailwind] {
            for selection in [None, Some(root)] {
                let file = code(&db, &doc, selection, styling, target).expect("export");
                for needle in ["347px", "91px", "Morning", "@container (max-height:120px)", "@container (min-width:500px)"] {
                    assert!(file.contains(needle), "missing {needle} in {file}");
                }
                for needle in ["87px", "93px", "100dvh"] {
                    assert!(!file.contains(needle), "unexpected {needle} in {file}");
                }
                if matches!(target, Target::React(_)) {
                    let (definition, usage) = file.split_once("export default").expect("module");
                    assert!(definition.contains("function Card(") && !definition.contains("347px"), "{file}");
                    assert!(usage.contains("<Card") && usage.contains("347px") && usage.contains("91px"), "{file}");
                }
            }
        }
    }
    assert_eq!(doc.to_json(), before);
}

#[test]
fn template_attribute_expressions_keep_the_custom_properties_they_name() {
    let db = Db::in_memory().expect("db");
    let (_, call) = mcp(&db);
    let revision = call("listComponents", json!({}))["revision"].clone();
    call("importComponent", json!({"symbol":"Dot","expectedRevision":revision,
        "code":r#"export function Dot({on}: {on?: boolean}) { return <svg width="8" height="8"><circle r="4" fill={on ? "var(--on)" : "var(--off)"} /></svg> }"#}));
    let written = call("writeHtml", json!({"html":"<style>:root{--on:green;--off:gray;--unused:red}</style><section><Dot /></section>"}));
    let root = &written["rootIds"][0];
    let result = call("exportCode", json!({"rootId":root}));
    let code = result["code"].as_str().expect("module");
    assert!(code.contains("var(--on)") && code.contains("--on:green") && code.contains("--off:gray"), "{code}");
    assert!(result["warnings"].to_string().contains("uncertain"), "{result}");
}

#[test]
fn scoped_exports_skip_assets_of_rules_that_cannot_match_but_resolve_reachable_ones() {
    let db = Db::in_memory().expect("db");
    let image = db.create_asset(None, "Cover", "image/png", b"png").expect("asset");
    let (doc, root) = sample(&format!(r#"<style>
        .other-page .card{{background-image:url(asset:missing);color:red}}
        .card{{background-image:url(asset:{image})}}
        </style><div class='card'>Radio</div>"#));
    for target in [Target::Html, Target::React(Lang::Jsx), Target::EffectUi] {
        let out = export(&db, &doc, Some(&root), Styling::Inline, target, Options::default()).expect("scoped");
        assert!(out.code.contains(".other-page .card") && out.code.contains("color:red"), "{}", out.code);
        assert!(out.code.contains("data:image/png;base64,cG5n") && !out.code.contains("asset:"), "{}", out.code);
    }
    let (hover, root) = sample("<style>.card:hover{background-image:url(asset:missing)}</style><div class='card'>Radio</div>");
    assert!(export(&db, &hover, Some(&root), Styling::Inline, Target::Html, Options::default()).is_err());
    let (toggled, root) = sample("<style>.card.on{background-image:url(asset:missing)}</style><div class='card'>Radio</div>");
    let toggled = toggled.apply(&Transaction::new("Toggle", vec![sheet_model::Operation::InteractionAdd {
        id: root.clone(),
        interaction: serde_json::from_value(json!({"id":"a","trigger":{"kind":"click"},"action":{"kind":"toggleClass","class":"on","target":root}})).expect("interaction"),
    }])).expect("interactions").document;
    assert!(export(&db, &toggled, Some(&root), Styling::Inline, Target::Html, Options::default()).is_err());
}

#[test]
fn hidden_instance_layers_do_not_resolve_their_override_assets() {
    let db = Db::in_memory().expect("db");
    let (design, call) = mcp(&db);
    let revision = call("listComponents", json!({}))["revision"].clone();
    call("importComponent", json!({"symbol":"Cover","expectedRevision":revision,
        "code":r#"export function Cover() { return <figure><img src="https://example.com/a.png" /><figcaption>Night</figcaption></figure> }"#}));
    let written = call("writeHtml", json!({"html":"<section><Cover /></section>"}));
    let root = written["rootIds"][0].as_str().expect("root").to_owned();
    let doc = db.get(&design).expect("design").document;
    assert!(export(&db, &doc, Some(&root), Styling::Inline, Target::React(Lang::Jsx), Options::default()).is_ok());
    let instance = doc.instances.values().find(|i| doc.nodes.contains_key(&i.root_id) && doc.template_owner(&i.root_id).is_none()).expect("instance");
    let image = instance.bindings.keys().find(|id| doc.element(id).is_some_and(|e| e.tag == "img")).expect("live image").clone();
    let missing = "/api/asset/asset_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let doc = doc.apply(&Transaction::new("Override", vec![sheet_model::Operation::InstanceSetOverride {
        instance_id: instance.id.clone(), id: image.clone(),
        value: sheet_model::Override::Attributes { attributes: [("src".into(), Some(missing.into()))].into(), properties: Default::default() },
    }])).expect("override").document;
    assert!(export(&db, &doc, Some(&root), Styling::Inline, Target::React(Lang::Jsx), Options::default()).is_err());
    let hidden = doc.apply(&Transaction::new("Hide", vec![sheet_model::Operation::LayerSetState {
        id: image, state: sheet_model::LayerState { hidden: true, locked: false },
    }])).expect("hide").document;
    let out = export(&db, &hidden, Some(&root), Styling::Inline, Target::React(Lang::Jsx), Options::default()).expect("hidden image");
    assert!(out.code.contains("Night") && !out.code.contains("asset_bbbb"), "{}", out.code);
}

#[test]
fn container_rules_feed_the_font_report_and_responsive_rules_feed_embedding() {
    let db = Db::in_memory().expect("db");
    let (doc, root) = sample(r#"<style>
        .box{container-type:inline-size;width:400px}
        .t{font-family:Inter}
        @container (min-width:100px){.t{font-family:'IBM Plex Mono';font-weight:500}}
        @container (min-width:9000px){.t{font-family:'Space Mono';font-weight:700}}
        @media (min-width:9000px){.t{font-weight:700}}
        </style><div class='box'><p class='t'>Air</p></div>"#);
    let options = Options { embed_fonts: true, full_css: false };
    let out = export(&db, &doc, Some(&root), Styling::Inline, Target::Html, options).expect("embedded");
    assert!(out.fonts.iter().any(|f| f.family.contains("IBM Plex Mono") && f.weight == 500), "{:?}", out.fonts);
    assert!(out.fonts.iter().all(|f| !f.family.contains("Space Mono")), "{:?}", out.fonts);
    for face in ["font-family:'IBM Plex Mono';font-weight:500", "font-family:'IBM Plex Mono';font-weight:700", "font-family:'Space Mono';font-weight:700"] {
        assert!(out.code.contains(face), "missing {face}");
    }
    assert!(!out.code.contains("font-family:'Space Mono';font-weight:400"));
    assert_eq!(font_requirements(&doc, Some(&root), true).expect("preflight"), out.fonts);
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
    let plain = export(&db, &doc, Some(&root), Styling::Inline, Target::Html, Options::default()).expect("plain");
    assert!(!plain.code.contains("@font-face"));
    assert!(plain.fonts.iter().all(|f| !f.embedded));
    let options = Options { embed_fonts: true, full_css: false };
    let packaged = export(&db, &doc, Some(&root), Styling::Inline, Target::Html, options).expect("packaged");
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
    assert!(export(&db, &doc, Some(&root), Styling::Inline, Target::React(Lang::Jsx), options).is_err());
    assert!(export(&db, &doc, Some(&root), Styling::Inline, Target::EffectUi, options).is_err());
    assert!(Options::from_args(&json!({"embedFonts":"yes"}), "html").is_err());
    assert!(Options::from_args(&json!({"fullCss":1}), "tsx").is_err());
}

#[test]
fn effect_ui_embeds_image_prop_defaults_and_values_but_not_plain_text() {
    let db = Db::in_memory().expect("db");
    let (_, call) = mcp(&db);
    let default = db.create_asset(None, "Default", "image/png", b"png").unwrap();
    let custom = db.create_asset(None, "Custom", "image/png", b"abc").unwrap();
    let source = format!(r#"export const Photo = (h: Html.H<M>,
        {{ url = "/api/asset/{default}", caption = "/api/asset/plain-text" }}: {{ url?: string; caption?: string }} = {{}}) =>
        h.figure(h.img.attr("src", url), h.figcaption.children(caption))"#);
    call("importComponent", json!({"symbol": "Photo", "expectedRevision": 0, "code": source}));
    let written = call("writeHtml", json!({
        "html": format!(r#"<section><Photo url="/api/asset/{custom}" caption="/api/asset/usage-text" /></section>"#)
    }));
    let exported = call("exportCode", json!({"format": "effect-ui", "rootId": written["rootIds"][0]}));
    let code = exported["code"].as_str().expect("Effect UI code");
    for expected in [r#"url = "data:image/png;base64,cG5n""#, r#"url: "data:image/png;base64,YWJj""#,
        r#"caption = "/api/asset/plain-text""#, r#"caption: "/api/asset/usage-text""#] {
        assert!(code.contains(expected), "missing {expected} in {code}");
    }
    assert!(!code.contains(&default) && !code.contains(&custom), "{code}");
}

#[test]
fn mcp_tools_and_native_export_support_effect_ui_end_to_end() {
    let db = Db::in_memory().expect("db");
    let (design, call) = mcp(&db);
    let badge_source = r#"
export const Badge = <M>(h: Html.H<M>, { label = "New" }: { readonly label?: string } = {}) =>
  h.span.class("badge").children(label);
"#;
    let imported = call("importComponent", json!({
        "symbol": "Badge",
        "path": "src/Badge.ts",
        "code": badge_source,
        "expectedRevision": 0,
    }));
    let cid = imported["componentId"].as_str().expect("componentId");
    let inspected = call("getComponent", json!({ "componentId": cid, "format": "effect-ui" }));
    assert!(inspected["code"].as_str().expect("code").contains("export const Badge = <M>(h: Html.H<M>,"), "{inspected}");

    let written = call("writeHtml", json!({
        "html": r#"<style>.badge{color:navy}</style><section style="display:flex"><Badge label="Live" /></section>"#
    }));
    let root = &written["rootIds"][0];

    let exported = call("exportCode", json!({ "format": "effect-ui", "rootId": root }));
    let code = exported["code"].as_str().expect("effect-ui code");
    assert!(code.contains("import { Html, HtmlHead } from \"effect/ui/html\";"), "{code}");
    assert!(code.contains("export const Badge = <M>(h: Html.H<M>,"), "{code}");
    assert!(code.contains("Badge(h, { label: \"Live\" })"), "{code}");
    assert!(code.contains("HtmlHead.style(css)"), "{code}");

    let tw = call("exportCode", json!({ "format": "tailwind", "language": "effect-ui", "rootId": root }));
    assert!(tw["code"].as_str().expect("tw code").contains(".class(\"flex"), "{tw}");

    let design_export = call("exportDesign", json!({ "format": "effect-ui", "styling": "tailwind", "rootId": root }));
    assert!(design_export["filename"].as_str().expect("filename").ends_with(".ts"), "{design_export}");
    assert!(design_export["data"].as_str().expect("data").contains("Html.component("), "{design_export}");

    let doc = std::sync::Arc::new(db.get(&design).expect("design").document);
    let req = crate::export::Request { format: crate::export::Format::EffectUi, root: None, scale: 1.0, embed_fonts: false, svg: None };
    let crate::export::Rendered::Bytes(bytes) = req.run(&db, &doc, &Default::default()).expect("native export effect-ui") else { panic!("expected code") };
    let text = String::from_utf8(bytes).expect("utf8");
    assert!(text.contains("Html.component("), "{text}");
}

#[test]
fn exporting_one_component_omits_other_scoped_size_rules_but_keeps_its_inactive_rules() {
    let db = Db::in_memory().expect("db");
    let (doc, first) = sample(r#"<style>
        @container a (min-width:1200px){[data-scope_first]{display:flex}}
        @container b (max-height:160px){[data-scope_other]{display:none}}
        </style>
        <section style="container:a / inline-size;width:280px"><div data-scope_first>First</div></section>
        <section style="container:b / size;width:220px;height:280px"><div data-scope_other>Other</div></section>"#);
    for target in [Target::Html, Target::React(Lang::Tsx), Target::EffectUi] {
        let file = code(&db, &doc, Some(&first), Styling::Inline, target).expect("selection");
        assert!(file.contains("@container a (min-width:1200px)"), "{file}");
        assert!(!file.contains("data-scope_other"), "{file}");
        let all = export(&db, &doc, Some(&first), Styling::Inline, target, Options { full_css: true, ..Default::default() }).expect("full CSS");
        assert!(all.code.contains("@container b (max-height:160px)"));
    }
}
