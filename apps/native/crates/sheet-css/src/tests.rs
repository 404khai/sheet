use sheet_model::Document;

use crate::cascade::{Env, StyledTree};
use crate::color::Rgba;
use crate::length::Length;
use crate::style::{ComputedStyle, Display, FlexDirection};

#[test]
fn a_nested_layout_can_explicitly_inherit_its_parents_spacing_and_alignment() {
    let doc = Document::empty("d", "Layout", 0.);
    let plan = doc.import_html("<div style='display:flex;gap:8px 12px;align-items:center;justify-content:space-between'>\
        <div style='display:flex;row-gap:inherit;column-gap:inherit;align-items:inherit;justify-content:inherit'></div>\
        <div style='display:flex'></div></div>", sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&sheet_model::Transaction::new("Layout", plan.operations)).unwrap().document;
    let tree = StyledTree::build(&doc, &doc.roots, Env { viewport: (800., 600.) });
    let index = doc.index();
    let kids = index.children(&doc.roots[0]);
    let style = |id: &str| &tree.nodes[tree.by_id[id]].style;
    let child = style(&kids[0]);
    assert_eq!(child.row_gap.fixed(), Some(8.));
    assert_eq!(child.column_gap.fixed(), Some(12.));
    assert_eq!(child.align_items, Some(crate::style::Align::Center));
    assert_eq!(child.justify_content, Some(crate::style::Align::SpaceBetween));
    assert_eq!(style(&kids[1]).column_gap.fixed(), Some(0.));
    assert_ne!(style(&kids[1]).align_items, child.align_items);
}

#[test]
fn motion_candidates_include_repeated_inline_styles_and_input_only_rules() {
    use crate::cascade::MotionHint;
    let doc = Document::empty("d", "Motion", 0.);
    let html = "<style>main:hover .badge {animation: flash 2s} .fade {transition-duration: .2s}</style>
        <main><i class='badge'></i><i class='fade'></i><i style='transition:all .2s'></i><i style='transition:all .2s'></i><b></b></main>";
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&sheet_model::Transaction::new("Motion", import.operations)).unwrap().document;
    let tree = StyledTree::build(&doc, &doc.roots, Env { viewport: (800., 600.) });
    let ids = doc.index();
    let children = ids.children(&doc.roots[0]);
    let flags: Vec<_> = children.iter().map(|id| tree.nodes[tree.by_id[id]].motion).collect();
    assert_eq!(flags, [MotionHint::Interactive, MotionHint::Declared, MotionHint::Declared, MotionHint::Declared, MotionHint::None]);
}

#[test]
fn resetting_a_custom_property_reveals_the_fallback_instead_of_the_inherited_value() {
    let style = style_of("<style>:root{--surface:red}</style><nav style='--surface:INITIAL;background-color:var(--surface,#ee4411)'></nav>");
    assert_eq!(style.background_color.to_hex(), "#ee4411");
}

#[test]
fn failed_variable_substitution_unsets_the_winning_declaration() {
    let style = style_of("<style>:root{color:#446688}nav{background-color:red;color:green}</style>\
        <nav style='--surface:initial;background-color:var(--surface);color:var(--missing)'></nav>");
    assert!(!style.background_color.is_visible());
    assert_eq!(style.color.to_hex(), "#446688");
    let shorthand = style_of("<style>nav{background-color:red}</style><nav style='background:var(--missing)'></nav>");
    assert!(!shorthand.background_color.is_visible());
}

#[test]
fn preview_checks_each_control_independently_and_keeps_repeated_tests_consistent() {
    let document = Document::empty("d", "Controls", 0.);
    let html = document.import_html("<main><input type='checkbox' checked><input type='checkbox'><input type='checkbox' checked>\
        <select multiple><option selected>First</option><option>Second</option></select><input type='text'></main>",
        sheet_model::html::Target::Append { parent: None }).unwrap();
    let document = document.apply(&sheet_model::Transaction::new("Preview", html.operations)).unwrap().document;
    let index = document.index();
    let possible = |s| crate::rules::preview_selector_matches(&document, &index, s);
    for selector in [
        "input:checked + input:checked", "input:not(:checked) + input:not(:checked)",
        "input:checked + input:checked + input:not(:checked):hover:not(:active)",
        "option:checked + option:checked", "option:not(:checked) + option:not(:checked)",
        "option:checked + option:not(:checked)", "option:not(:checked) + option:checked",
    ] {
        assert!(possible(selector), "{selector}");
    }
    for selector in ["input:checked:not(:checked)", "option:checked:not(:checked)", "input[type=text]:checked",
        ".elsewhere input:checked + input:checked", "input:checked + .missing:checked"] {
        assert!(!possible(selector), "{selector}");
    }
}

#[test]
fn preview_probes_positive_and_negated_interactions_independently() {
    let document = Document::empty("d", "Preview", 0.);
    let html = document.import_html("<nav class='card'></nav>", sheet_model::html::Target::Append { parent: None }).unwrap();
    let document = document.apply(&sheet_model::Transaction::new("Preview", html.operations)).unwrap().document;
    let index = document.index();
    let possible = |s| crate::rules::preview_selector_matches(&document, &index, s);
    assert!(possible(".card:hover:not(:active)"));
    assert!(possible(".card:active:not(:hover)"));
    assert!(possible(".card:is(:focus-visible,:hover):not(:active)"));
    assert!(!possible(".missing:hover:not(:active)"));
    assert!(!possible(".card:hover:not(:hover)"));
}

#[test]
fn design_materials_allow_an_explicit_blur_and_ordered_backdrop_filters() {
    let s = style_of("<div style='-sheet-material:liquid-glass dark;backdrop-filter:blur(3px) saturate(120%) blur(4px) brightness(0.8)'></div>");
    assert_eq!(s.backdrop_blur(), 3.);
    let filter = s.effects.as_ref().expect("effects").backdrop_css();
    assert_eq!(filter, "blur(3px) saturate(1.2) blur(4px) brightness(0.8)");
    assert!(crate::cascade::supports_declaration("backdrop-filter", &filter));
    let adjacent = style_of("<div style='backdrop-filter:brightness(2) blur(3px) blur(4px) saturate(1)'></div>");
    assert_eq!(adjacent.effects.as_ref().expect("effects").backdrop_css(), "brightness(2) blur(5px) saturate(1)");
    let clear = style_of("<div style='-sheet-material:liquid-glass;-webkit-backdrop-filter:blur(0px)'></div>");
    assert_eq!(clear.backdrop_blur(), 0.);
    assert!(clear.material().is_some());
}

#[test]
fn design_materials_inherit_the_effective_filter_without_inheriting_the_material() {
    let parent = style_of("<div style='-sheet-material:vibrancy'></div>");
    for property in ["backdrop-filter", "-webkit-backdrop-filter"] {
        let child = crate::style::compute(&[(property.into(), "inherit".into())].into(), &parent, 16., (800., 600.));
        assert_eq!(child.material(), None);
        assert_eq!(child.backdrop_blur(), 28.);
        assert_eq!(child.effects.as_ref().expect("effects").backdrop_css(), "blur(28px) saturate(1.65)");
    }
}

#[test]
fn design_materials_cascade_without_leaking_to_children_or_rewriting_fills() {
    use sheet_model::material::{Kind, Material, PROPERTY};
    use crate::cascade::supports_declaration;
    let mut doc = doc();
    let rules = &mut doc.stylesheets.get_mut("s").expect("sheet").rules;
    rules.get_mut("r1").expect("root").declarations.insert("--panel".into(), "VIBRANCY-SIDEBAR dark".into());
    rules.get_mut("r2").expect("card").declarations.insert(PROPERTY.into(), "var(--panel)".into());
    rules.get_mut("r3").expect("button").declarations.insert(PROPERTY.into(), "inherit".into());
    let env = Env { viewport: (800., 600.) };
    let tree = StyledTree::build(&doc, &doc.roots, env);
    let style = |id: &str| &tree.nodes[tree.by_id[id]].style;
    let sidebar = Material { kind: Kind::Sidebar, dark: true };
    assert_eq!(style("card").material(), Some(sidebar));
    assert_eq!(style("card").background_color.to_hex(), "#38bdf8");
    assert!(style("card").box_color().expect("tint").a < 1.);
    assert_eq!(style("card").backdrop_blur(), sidebar.kind.blur());
    assert_eq!(style("title").material(), None);
    assert_eq!(style("btn").material(), Some(sidebar));
    let inspected = StyledTree::inspect(&doc, &None, env, &["card".into()].into(), &Default::default(), Default::default());
    assert_eq!(inspected["card"].effective[PROPERTY], "vibrancy-sidebar dark");
    assert_eq!(inspected["card"].sources[PROPERTY].variables[0].property, "--panel");

    assert!(supports_declaration(PROPERTY, &sidebar.css()));
    assert!(supports_declaration(PROPERTY, "none"));
    assert!(!supports_declaration(PROPERTY, "vibrancy light dark"));
    for (name, expected) in [("invalid", Some(sidebar)), ("none", None), ("unset", None)] {
        let Some(sheet_model::Node::Element(card)) = doc.nodes.get_mut("card") else { panic!("card") };
        card.styles.insert(PROPERTY.into(), name.into());
        let tree = StyledTree::build(&doc, &doc.roots, env);
        assert_eq!(tree.nodes[tree.by_id["card"]].style.material(), expected);
    }
}

fn doc() -> Document {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "card":{"kind":"element","id":"card","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{"class":"card big"},"styles":{"padding":"8px 12px"}},
        "title":{"kind":"element","id":"title","parentId":"card","order":1,"namespace":"html","tag":"h2","attributes":{},"styles":{}},
        "t":{"kind":"text","id":"t","parentId":"title","order":1,"text":"Hello"},
        "btn":{"kind":"element","id":"btn","parentId":"card","order":2,"namespace":"html","tag":"button","attributes":{"class":"btn"},"styles":{"color":"red"}}
      },
      "roots":["card"],
      "stylesheets":{"s":{"id":"s","name":"Main","order":1,"ruleOrder":["r1","r2","r3","r4"],"rules":{
        "r1":{"id":"r1","selector":":root","declarations":{"--accent":"#38bdf8","--pad":"4px","font-family":"\"JetBrains Mono\", monospace"},"conditions":[],"order":1},
        "r2":{"id":"r2","selector":".card","declarations":{"display":"flex","flex-direction":"column","background-color":"var(--accent)","width":"calc(100% - 2 * var(--pad))"},"conditions":[],"order":2},
        "r3":{"id":"r3","selector":".card > .btn","declarations":{"color":"blue !important","padding":"var(--missing, 3px)"},"conditions":[],"order":3},
        "r4":{"id":"r4","selector":".big h2","declarations":{"font-size":"2em"},"conditions":[{"kind":"media","query":"(min-width: 2000px)"}],"order":4}
      }}},
      "stylesheetOrder":["s"],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    match Document::parse(json) {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn packed_theme_modes_apply_above_on_and_inside_the_component_only() {
    use sheet_model::{Operation, Transaction, component_pack::Snapshot, html::Target, jsx};
    let source = Document::empty("source", "Source", 0.);
    let panel = source.import_component(&jsx::Import {
        symbol: "Panel".into(),
        code: r#"function Panel({mode}) { return <main data-theme={mode} style={{color:'var(--ink)'}}><section data-theme="dark"><span style={{color:'var(--ink)'}}>Text</span></section></main>; }"#.into(),
        css: Some(r#":root { --ink: black } [data-theme="dark"] { --ink: white }"#.into()),
        ..Default::default()
    }).unwrap();
    let source = source.apply(&Transaction::new("Panel", panel.operations)).unwrap().document;
    let dest = Document::empty("dest", "Destination", 0.);
    let page = dest.import_html("<div data-theme='dark' style='--ink:red;color:var(--ink)'></div>", Target::Append { parent: None }).unwrap();
    let ancestor = &page.roots[0];
    let dest = dest.apply(&Transaction::new("Page", page.operations)).unwrap().document;
    let (id, mut ops) = Snapshot::capture(&source, &panel.component_id).unwrap().plan(&dest).unwrap();
    for (root, parent) in [("plain", None), ("on", None), ("inside", Some(ancestor.clone()))] {
        let mut props = std::collections::BTreeMap::new();
        if root == "on" { props.insert("mode".into(), sheet_model::PropValue::Text("dark".into())); }
        ops.push(Operation::InstanceCreate {
            id: None, component_id: id.clone(), root_id: Some(root.into()), parent_id: parent, order: 2.,
            props, slots: Default::default(),
        });
    }
    let doc = dest.apply(&Transaction::new("Place", ops)).unwrap().document;
    let tree = StyledTree::build(&doc, &doc.roots, Env { viewport: (800., 600.) });
    let color = |id: &str| tree.nodes[tree.by_id[id]].style.color.to_hex();
    let index = doc.index();
    assert_eq!(color(ancestor), "#ff0000");
    assert_eq!(color("plain"), "#000000");
    assert_eq!(color("on"), "#ffffff");
    assert_eq!(color("inside"), "#ffffff");
    assert_eq!(color(&index.children(&index.children("plain")[0])[0]), "#ffffff");
}

#[test]
fn packed_animation_names_leave_shared_colour_variables_intact() {
    use sheet_model::{Condition, Operation, Transaction, component_pack::Snapshot, jsx};
    let source = Document::empty("source", "Source", 0.);
    let panel = source.import_component(&jsx::Import {
        symbol: "Panel".into(),
        code: "function Panel() { return <article className='panel'><span /></article>; }".into(),
        css: Some("@keyframes red { to { opacity: 0 } }
            .panel { --token: red; color: var(--token); animation: var(--token) 1s }
            span { --alias: var(--token); color: var(--alias); animation-name: var(--alias) }".into()),
        ..Default::default()
    }).unwrap();
    let source = source.apply(&Transaction::new("Panel", panel.operations)).unwrap().document;
    let dest = Document::empty("dest", "Destination", 0.);
    let (id, mut ops) = Snapshot::capture(&source, &panel.component_id).unwrap().plan(&dest).unwrap();
    ops.push(Operation::InstanceCreate {
        id: None, component_id: id, root_id: Some("placed".into()), parent_id: None, order: 1.,
        props: Default::default(), slots: Default::default(),
    });
    let doc = dest.apply(&Transaction::new("Place", ops)).unwrap().document;
    let name = doc.stylesheets.values().flat_map(|s| s.rules.values()).flat_map(|r| &r.conditions)
        .find_map(|c| match c { Condition::Keyframes { name, .. } => Some(name), _ => None }).unwrap();
    assert_ne!(name, "red");
    let child = doc.index().children("placed")[0].clone();
    let ids = ["placed".to_owned(), child.clone()].into();
    let styles = StyledTree::matched_declarations(&doc, &None, Env { viewport: (800., 600.) }, &ids, &Default::default());
    assert_eq!(styles["placed"]["color"], "red");
    assert_eq!(styles["placed"]["animation"], format!("{name} 1s"));
    assert_eq!(styles[&child]["color"], "red");
    assert_eq!(&styles[&child]["animation-name"], name);
}

#[test]
fn repeated_cards_match_the_uncached_inspection_cascade() {
    use crate::cascade::DynamicState;
    let html = "<style>
        :root{--ink:#203040}
        article{container-type:inline-size}
        p,p:first-child{color:var(--ink);padding:1em}
        article p{color:#777}
        p:hover{padding:2em}
        span{container-name:inherit;container-type:inherit}
        @container (min-width: 400px){strong{font-size:21px}}
        </style>
        <article><p>A</p><p>B</p><p>C</p><p>D</p><p hidden>E</p><p style='color:red'>F</p>
            <input type='hidden'><input><strong>G</strong></article>
        <article style='--ink:blue'><p>H</p><strong>I</strong></article>
        <article style='font-size:12px'><p>J</p><p>K</p></article>
        <article style='container-name:first'><span></span><span></span></article>
        <article style='container-name:second'><span></span></article>
        <svg><path fill='blue'/><path fill='red'/></svg>";
    let base = Document::empty("d", "Cards", 0.);
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("plan");
    let d = base.apply(&sheet_model::Transaction::new("Cards", plan.operations)).expect("apply").document;
    let env = Env { viewport: (900., 600.) };
    let ids = d.nodes.keys().cloned().collect();
    let sizes = std::collections::HashMap::from([(d.roots[0].clone(), (480., 200.)), (d.roots[1].clone(), (320., 200.))]);
    let children = d.index().children(&d.roots[0]).to_vec();
    for hovered in [None, Some(children[2].as_str())] {
        let state = DynamicState { hovered, ..Default::default() };
        let tree = StyledTree::build_live(&d, &d.roots, env, &sizes, state);
        let reference = StyledTree::live_styles(&d, &d.roots, env, &sizes, state, &ids).tree;
        assert_eq!(tree.by_id, reference.by_id);
        for (a, b) in tree.nodes.iter().zip(&reference.nodes) {
            assert_eq!((&a.source, &a.parent, &a.children, &a.attributes), (&b.source, &b.parent, &b.children, &b.attributes));
            assert_eq!((&a.style, &a.uses, &a.container), (&b.style, &b.uses, &b.container), "{:?}", a.source);
        }
    }
}

#[test]
fn feature_queries_only_apply_supported_values_and_remain_in_exports() {
    use crate::cascade::supports_matches;
    for yes in [
        "(display:grid)", "(display:flex) and (gap: 1rem)", "(unknown:x) or (color: #2248e8)",
        "not (not-a-css-prop:abc)", "((display: flex) and (font-weight:700)) or (unsupported:no)",
        "(width: calc(100% - 12px))", "(--brand: blue)", "selector(.kicker:hover)",
    ] {
        assert!(supports_matches(yes), "{yes}");
    }
    for no in [
        "(display: pretend)", "(display: grid) and (not-a-css-prop:abc)", "(unknown:1) or (width: potato)",
        "not (color: rgb(10, 50, 80))", "((color:red) and (display:grid)", "(gap:bad)",
        "selector(:unknown)", "not (width: 1px", "(opacity:1) and (color:red) or (color:blue)",
    ] {
        assert!(!supports_matches(no), "{no}");
    }
    let base = doc();
    let html = "<style>.line{color:#006245}@supports (not-a-css-prop:abc){.line{color:#cc1111}}@supports (display:flex){.line{display:flex}}</style><div class='line'>Feature</div>";
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("plan");
    let root = &plan.roots[0];
    let d = base.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
    let env = Env { viewport: (640., 360.) };
    let tree = StyledTree::build(&d, &d.roots, env);
    assert_eq!(tree.nodes[tree.by_id[root]].style.color.to_hex(), "#006245");
    assert_eq!(tree.nodes[tree.by_id[root]].style.display, Display::Flex);
    assert!(!crate::rules::rules_for(&d, env.viewport, root).iter().any(|r| r.declarations.values().any(|v| v == "#cc1111")));
    assert!(d.to_css().contains("@supports (not-a-css-prop:abc)"));
}

#[test]
fn hidden_layers_leave_layout_but_locks_leave_it_intact() {
    use sheet_model::{LayerState, Operation, Transaction};
    let base = doc();
    let build = |d: &Document| StyledTree::build(d, &d.roots, Env { viewport: (640., 360.) });
    let change = |hidden| base.apply(&Transaction::new("Layer", vec![Operation::LayerSetState {
        id: "title".into(), state: LayerState { locked: true, hidden },
    }])).expect("apply").document;
    let (before, locked) = (build(&base), build(&change(false)));
    assert_eq!(before.by_id, locked.by_id);
    assert_eq!(before.nodes.len(), locked.nodes.len());
    for (a, b) in before.nodes.iter().zip(&locked.nodes) {
        assert_eq!((&a.source, &a.style, &a.attributes, &a.children), (&b.source, &b.style, &b.attributes, &b.children));
    }
    let tree = build(&change(true));
    assert!(!tree.by_id.contains_key("title") && !tree.by_id.contains_key("t") && tree.by_id.contains_key("btn"));
}

#[test]
fn inspection_follows_actual_shorthands_importance_inheritance_and_mode_bindings() {
    use crate::cascade::{DynamicState, Origin};
    use sheet_model::{Transaction, html::Target};
    let base = doc();
    let html = r##"<style>
        :root { --signal: #336699; --alias: var(--signal); --weight: 700; }
        [data-theme="night"] { --signal: #2248e8 }
        .kicker { display:flex; gap:8px 20px; background: var(--missing, var(--alias)) !important; font-weight:var(--weight); color:#2248e8 }
        .kicker:hover { color:#d05020 }
    </style><section data-theme="night"><div class="kicker" style="background-color:red"><span>Radio</span></div></section>"##;
    let plan = base.import_html(html, Target::Append { parent: None }).expect("import");
    let root = &plan.roots[0];
    let d = base.apply(&Transaction::new("Import", plan.operations)).expect("apply").document;
    let index = d.index();
    let row = &index.children(root)[0];
    let child = &index.children(row)[0];
    let ids = [row.clone(), child.clone()].into();
    let env = Env { viewport: (640., 360.) };
    let inspect = |state| StyledTree::inspect(&d, &None, env, &ids, &Default::default(), state);
    let rest = inspect(DynamicState::default());
    let fill = &rest[row].sources["background-color"];
    assert!(fill.declaration.important);
    assert_eq!(fill.declaration.property, "background");
    assert!(matches!(&fill.declaration.origin, Origin::Rule { selector, .. } if selector == ".kicker"));
    assert_eq!(fill.variables.iter().map(|v| v.property.as_str()).collect::<Vec<_>>(), ["--alias", "--signal"]);
    assert_eq!(fill.variables[1].node.as_ref(), Some(root));
    assert_eq!(rest[row].effective["background-color"], "#2248e8");
    assert_eq!(rest[row].effective["column-gap"], "20px");
    assert_eq!(rest[row].effective["row-gap"], "8px");
    assert_eq!(rest[row].sources["column-gap"].declaration.property, "gap");
    assert_eq!(rest[child].effective["font-weight"], "700");
    assert_eq!(rest[child].sources["font-weight"].declaration.node.as_ref(), Some(row));
    assert!(rest[child].declared.is_empty());
    assert!(!rest[child].sources.contains_key("background-color"));
    let hover = inspect(DynamicState { hovered: Some(child), ..Default::default() });
    assert_eq!(hover[child].effective["color"], "#d05020");
    assert!(matches!(&hover[child].sources["color"].declaration.origin, Origin::Rule { selector, .. } if selector == ".kicker:hover"));
    assert_eq!(rest[row].declared, StyledTree::matched_declarations(&d, &None, env, &ids, &Default::default())[row]);
}

#[test]
fn cascade_vars_and_inheritance() {
    let d = doc();
    let t = StyledTree::build(&d, &d.roots, Env { viewport: (1440.0, 900.0) });
    let card = &t.nodes[t.by_id["card"]].style;
    assert_eq!(card.display, Display::Flex);
    assert_eq!(card.flex_direction, FlexDirection::Column);
    assert_eq!(card.background_color.to_hex(), "#38bdf8");
    assert_eq!(card.width, Length::Calc { px: -8.0, pct: 100.0 });
    assert_eq!(card.padding.left, Length::px(12.0));
    assert_eq!(&*card.font_family, "\"JetBrains Mono\", monospace");

    let title = &t.nodes[t.by_id["title"]].style;
    // The media rule does not apply at 1440 px, so the UA heading size wins.
    assert_eq!(title.font_size, 24.0);
    assert_eq!(title.font_weight, 700.0);

    let btn = &t.nodes[t.by_id["btn"]].style;
    // `!important` in a sheet beats a normal inline declaration.
    assert_eq!(btn.color, Rgba::rgb8(0, 0, 255));
    assert_eq!(btn.padding.top, Length::px(3.0));
    let names = |id: &str| t.nodes[t.by_id[id]].uses.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(names("card"), ["accent", "pad"]);
    assert_eq!(names("btn"), ["missing"]);
}

#[test]
fn live_selectors_track_the_input_node_separately_from_the_styled_subject() {
    use crate::cascade::{DynamicState, LiveInput};
    use std::collections::HashSet;

    let mut d = doc();
    let rules = &mut d.stylesheets.get_mut("s").expect("sheet").rules;
    rules.get_mut("r2").expect("card rule").selector = ".card:hover > h2".into();
    rules.get_mut("r3").expect("button rule").selector = "h2:is(:hover, :active) + .btn".into();
    rules.get_mut("r4").expect("media rule").selector = "button:focus".into();
    let env = Env { viewport: (1100., 760.) };
    let ids = HashSet::from(["card".into(), "title".into(), "btn".into()]);
    let rest = StyledTree::live_styles(&d, &d.roots, env, &Default::default(), DynamicState::default(), &ids);
    assert!(rest.inputs["card"][&LiveInput::Hover].contains("title"));
    assert!(rest.inputs["title"][&LiveInput::Hover].contains("btn"));
    assert!(rest.inputs["title"][&LiveInput::Active].contains("btn"));
    assert!(!rest.inputs.contains_key("btn"));
    let hover = DynamicState { hovered: Some("title"), ..Default::default() };
    let live = StyledTree::live_styles(&d, &d.roots, env, &Default::default(), hover, &HashSet::from(["btn".into()]));
    assert_eq!(live.tree.nodes[live.tree.by_id["btn"]].style.color, Rgba::rgb8(0, 0, 255));
    assert_eq!(live.declarations["btn"]["color"], "blue !important");
}

#[test]
fn input_probes_preserve_compounds_and_match_the_full_sibling_cascade() {
    use crate::cascade::{DynamicState, LiveInput, StyleProbes};
    use std::collections::{HashMap, HashSet};
    let html = "<style>
        main {container-type:inline-size; --speed:120ms}
        main:hover {--speed:190ms}
        button:nth-child(even):hover:active {animation:flash var(--speed)}
        button:hover:active + button {transition:opacity 100ms}
        button:active:hover ~ button:last-of-type {animation-name:sweep}
        button:focus-visible:hover {animation-name:glow}
        @container (min-width:400px) {button:nth-child(2):hover {transition:color var(--speed)}}
        </style><main><button>A</button><button>B</button><button>C</button><button>D</button></main>";
    let base = Document::empty("d", "Probes", 0.);
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("buttons");
    let doc = base.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
    let env = Env { viewport: (900., 600.) };
    let sizes = HashMap::from([(doc.roots[0].clone(), (500., 200.))]);
    let index = doc.index();
    let buttons = index.children(&doc.roots[0]);
    let second = &buttons[1];
    let ids = buttons.iter().cloned().collect::<HashSet<_>>();
    let mut probes = StyleProbes::new(&doc, &doc.roots, env, &sizes, &ids);
    let inputs = &probes.inputs[second];
    let pressed = *inputs.keys().find(|state| state.contains(LiveInput::Active)).expect("hover and press");
    assert_eq!(pressed.iter().collect::<Vec<_>>(), [LiveInput::Hover, LiveInput::Active]);
    assert!(buttons[1..].iter().all(|id| inputs[&pressed].contains(id)));
    let focus = *inputs.keys().find(|state| state.contains(LiveInput::FocusVisible)).expect("hover and keyboard focus");
    assert!(focus.contains(LiveInput::Hover));
    let live = StyledTree::live_styles(&doc, &doc.roots, env, &sizes, Default::default(), &ids);
    for input in [LiveInput::Hover, LiveInput::Active] {
        assert!(live.inputs[second][&input].contains(second));
    }
    let over = DynamicState { hovered: Some(second), ..Default::default() };
    let down = DynamicState { active: Some(second), ..over };
    let focused = DynamicState { focus: Some(second), focus_visible: true, ..over };
    for (group, state) in [(pressed, down), (focus, focused), (LiveInput::Hover.into(), over), (pressed, down)] {
        let expected = StyledTree::live_declarations(&doc, &doc.roots, env, &sizes, state, &ids);
        for id in buttons {
            let value = probes.probe(second, group, &HashSet::from([id.clone()]));
            assert_eq!(value[id], expected[id], "state {group:?} on {id}");
        }
    }
    let down = probes.probe(second, pressed, &ids);
    assert_eq!(down[second]["animation"], "flash 190ms");
    assert_eq!(down[second]["transition"], "color 190ms");
    assert_eq!(down[&buttons[2]]["transition"], "opacity 100ms");
    assert_eq!(down[&buttons[3]]["animation-name"], "sweep");
    assert!(!probes.probe(&buttons[0], pressed, &ids)[second].contains_key("animation"));
}

#[test]
fn feature_queries_validate_tracks_opacity_ratios_filters_and_nested_variables() {
    use crate::cascade::{supports_declaration, supports_matches};
    for yes in [
        "(opacity: 50%)", "(aspect-ratio: 2 / 1)", "(aspect-ratio: auto 16/9)", "(aspect-ratio: 1.5)",
        "(grid-template-columns: repeat(2, 1fr 20px))", "(grid-template-columns: repeat(2, [start end] 1fr))",
        "(border: 1px solid red)", "(border-top: 2px dashed #000)", "(border-width: 1px 2px)",
        "(padding: calc(4px + var(--spacing)))",
        "selector(:nth-child(2))", "selector(:nth-child(2 of .item))",
    ] {
        assert!(supports_matches(yes), "{yes}");
    }
    for no in [
        "(opacity: 50%%)", "(aspect-ratio: 2 / potato)", "(aspect-ratio: 1 / 2 / 3)", "(aspect-ratio: -1)",
        "(aspect-ratio: auto2)", "(aspect-ratio: 2auto)",
        "(border: potato)", "(border: -1px solid red)", "(border: 1px 2px solid)",
        "(grid-template-columns: repeat(2, potato))", "(grid-template-columns: repeat(2, 1fr potato))",
        "selector(:nth-child(2 of :unknown))",
    ] {
        assert!(!supports_matches(no), "{no}");
    }
    assert!(supports_declaration("padding-top", "calc(4px + var(--spacing))"));
    assert!(!supports_declaration("padding-top", "calc(4px + novar(--spacing))"));
}

#[test]
fn nth_child_of_counts_only_matching_siblings() {
    let base = doc();
    let html = "<style>.row > :nth-child(2 of .item){color:#123456}</style><div class='row'><p class='item'>A</p><p class='other'>B</p><p class='item'>C</p></div>";
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("plan");
    let root = plan.roots[0].clone();
    let d = base.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (640., 360.) });
    let kids = d.index().children(&root).to_vec();
    let colors: Vec<String> = kids.iter().map(|k| tree.nodes[tree.by_id[k]].style.color.to_hex()).collect();
    assert_ne!(colors[1], "#123456");
    assert_eq!(colors[2], "#123456");
}

#[test]
fn empty_reads_the_same_children_in_full_and_partial_builds() {
    use sheet_model::{LayerState, Operation, Transaction};
    let mut base = doc();
    let rule = base.stylesheets.get_mut("s").and_then(|s| s.rules.get_mut("r4")).expect("rule");
    rule.selector = "h2:empty".into();
    rule.conditions.clear();
    rule.declarations.clear();
    rule.declarations.insert("background-color".into(), "#123456".into());
    let d = base.apply(&Transaction::new("Hide", vec![Operation::LayerSetState {
        id: "t".into(), state: LayerState { locked: false, hidden: true },
    }])).expect("apply").document;
    let env = Env { viewport: (640., 360.) };
    let tree = StyledTree::build(&d, &d.roots, env);
    assert_eq!(tree.nodes[tree.by_id["title"]].style.background_color.to_hex(), "#123456");
    let ids = ["title".to_owned()].into();
    let inspected = StyledTree::inspect(&d, &None, env, &ids, &Default::default(), Default::default());
    assert_eq!(inspected["title"].effective["background-color"], "#123456");
    let matched = StyledTree::matched_declarations(&d, &None, env, &ids, &Default::default());
    assert_eq!(matched["title"]["background-color"], "#123456");
}

#[test]
fn inspection_does_not_credit_a_parent_rule_for_a_user_agent_default() {
    use sheet_model::{Transaction, html::Target};
    let base = doc();
    let html = "<style>.lead{font-weight:700}</style><p class='lead'><strong>Bold</strong><span>Plain</span></p>";
    let plan = base.import_html(html, Target::Append { parent: None }).expect("import");
    let root = plan.roots[0].clone();
    let d = base.apply(&Transaction::new("Import", plan.operations)).expect("apply").document;
    let kids = d.index().children(&root).to_vec();
    let ids = kids.iter().cloned().collect();
    let inspected = StyledTree::inspect(&d, &None, Env { viewport: (640., 360.) }, &ids, &Default::default(), Default::default());
    assert_eq!(inspected[&kids[0]].effective["font-weight"], "700");
    assert!(!inspected[&kids[0]].sources.contains_key("font-weight"));
    assert_eq!(inspected[&kids[1]].sources["font-weight"].declaration.node.as_ref(), Some(&root));
}

#[test]
fn expand_into_matches_expand_for_shorthands_and_longhands() {
    for (k, v) in [
        ("width", "120px"),
        ("margin", "8px 16px"),
        ("padding", "4px 8px 12px"),
        ("inset", "0"),
        ("gap", "8px 12px"),
        ("overflow", "hidden auto"),
        ("border-radius", "6px 12px"),
        ("border", "1px solid #000"),
    ] {
        let mut via_into = Vec::new();
        crate::shorthand::expand_into(k, v, |lk, lv| via_into.push((lk.to_owned(), lv.to_owned())));
        assert_eq!(via_into, crate::shorthand::expand(k, v), "mismatch for {k}: {v}");
    }
}

#[test]
fn the_user_agent_sheet_keeps_pre_text_preformatted_and_leaves_other_tags_collapsing() {
    use crate::style::WhiteSpace;
    let base = Document::empty("d", "Pre", 0.0);
    let html = "<pre>a\n  b</pre><p>a\n  b</p><pre style=\"white-space:normal\">a</pre>";
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let d = base.apply(&sheet_model::Transaction::new("Pre", plan.operations)).expect("apply").document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (640., 360.) });
    let style = |root: &str| tree.nodes[tree.by_id[root]].style.clone();
    assert_eq!(style(&plan.roots[0]).white_space, WhiteSpace::Pre, "a browser's UA sheet keeps <pre> text on its own lines");
    assert_eq!(style(&plan.roots[1]).white_space, WhiteSpace::Normal, "<p> still collapses");
    assert_eq!(style(&plan.roots[2]).white_space, WhiteSpace::Normal, "an author declaration still wins over the UA sheet");
    let text = d.index().children(&plan.roots[0])[0].clone();
    assert_eq!(tree.nodes[tree.by_id[&text]].style.white_space, WhiteSpace::Pre, "the text inherits it from the <pre>");
}

#[test]
fn transform_and_translate_compose_in_css_order() {
    let mut d = Document::empty("d", "D", 0.0);
    let import = d
        .import_html(
            r#"<style>.box { translate: 40px 0; scale: 2 1; }</style><div id="b" class="box" style="rotate: 90deg; transform: translateY(5px)"></div>"#,
            sheet_model::html::Target::Append { parent: None },
        )
        .unwrap();
    d = d.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let id = d.roots[0].as_str();
    let tr = tree.nodes[tree.by_id[id]].style.transforms();
    assert!(
        matches!(
            tr,
            [
                crate::paint::Transform::Translate(_, _),
                crate::paint::Transform::Rotate(_),
                crate::paint::Transform::Scale(_, _),
                crate::paint::Transform::Translate(_, _),
            ]
        ),
        "expected CSS Transforms Level 2 order (translate, rotate, scale, transform), got {tr:?}"
    );
}

#[test]
fn direction_dir_and_flow_relative_properties_resolve_as_a_browser_does() {
    use crate::style::{Direction, TextAlign, UnicodeBidi};
    let mut d = Document::empty("d", "D", 0.0);
    let import = d
        .import_html(
            r#"<style>
            .later { margin-right: 3px } .later { margin-inline-start: 9px }
            .earlier { margin-inline-start: 9px } .earlier { margin-right: 3px }
            .both { padding-inline: 1px 2px; border-inline-start: 4px solid red; inset-inline-end: 5px; border-start-end-radius: 6px }
            p { text-align: right }
            .override { direction: ltr }
            </style>
            <div dir="rtl"><span class="later">a</span><span class="earlier">b</span><span class="both">c</span><p>d</p><ul><li>e</li></ul>
              <span dir="ltr">f</span><span dir="rtl" class="override">g</span><bdi>Hello</bdi><bdi>שלום</bdi><span dir="auto">123 עברית</span></div>
            <p>h</p>"#,
            sheet_model::html::Target::Append { parent: None },
        )
        .unwrap();
    d = d.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let index = d.index();
    let kids = index.children(&d.roots[0]).to_vec();
    let style = |id: &str| tree.nodes[tree.by_id[id]].style.clone();
    let root = style(&d.roots[0]);
    assert_eq!((root.direction, root.unicode_bidi), (Direction::Rtl, UnicodeBidi::Isolate));

    // The later declaration wins between a physical and a flow-relative longhand.
    let later = style(&kids[0]);
    assert_eq!((later.margin.right.clone(), later.margin.left.clone()), (Length::px(9.0), Length::ZERO));
    let earlier = style(&kids[1]);
    assert_eq!((earlier.margin.right.clone(), earlier.margin.left.clone()), (Length::px(3.0), Length::ZERO));
    let both = style(&kids[2]);
    assert_eq!((both.padding.right.clone(), both.padding.left.clone()), (Length::px(1.0), Length::px(2.0)));
    assert_eq!(both.border.right.width, 4.0);
    assert_eq!(both.inset.left, Length::px(5.0));
    assert_eq!(both.radius[0], [Length::px(6.0), Length::px(6.0)]);

    // `text-align: right` stays physical; `direction` inherits.
    let p = style(&kids[3]);
    assert_eq!((p.text_align, p.direction), (TextAlign::Right, Direction::Rtl));
    assert_eq!(p.text_align.logical(Direction::Rtl), TextAlign::Start);
    assert_eq!(TextAlign::Right.logical(Direction::Ltr), TextAlign::End);
    // A list's indent is `padding-inline-start`.
    let ul = style(&kids[4]);
    assert_eq!((ul.padding.right.clone(), ul.padding.left.clone()), (Length::px(40.0), Length::ZERO));

    // `dir` sits under author rules; `dir="auto"` and `<bdi>` read the first strong character.
    assert_eq!(style(&kids[5]).direction, Direction::Ltr);
    assert_eq!(style(&kids[6]).direction, Direction::Ltr);
    let bdi = style(&kids[7]);
    assert_eq!((bdi.direction, bdi.unicode_bidi), (Direction::Ltr, UnicodeBidi::Isolate));
    assert_eq!(style(&kids[8]).direction, Direction::Rtl);
    assert_eq!(style(&kids[9]).direction, Direction::Rtl);
    assert_eq!(style(&d.roots[1]).direction, Direction::Ltr);
}

#[test]
fn flow_relative_shorthands_expand_to_start_and_end() {
    use crate::shorthand::expand;
    let pairs = |k: &str, v: &str| expand(k, v).into_iter().map(|(a, b)| format!("{a}:{b}")).collect::<Vec<_>>();
    assert_eq!(pairs("margin-inline", "4px auto"), ["margin-inline-start:4px", "margin-inline-end:auto"]);
    assert_eq!(pairs("inset-block", "0"), ["inset-block-start:0", "inset-block-end:0"]);
    assert_eq!(pairs("border-inline-width", "1px 2px"), ["border-inline-start-width:1px", "border-inline-end-width:2px"]);
    assert_eq!(
        pairs("border-inline-end", "2px dashed blue"),
        ["border-inline-end-width:2px", "border-inline-end-style:dashed", "border-inline-end-color:blue"]
    );
}

#[test]
fn flow_relative_resets_inheritance_and_auto_direction_follow_the_resolved_side() {
    use crate::style::Direction;
    let mut d = Document::empty("d", "D", 0.0);
    let import = d
        .import_html(
            r#"<style>
            .reset { margin-left: 20px } .reset { margin-inline-start: initial }
            .parent { padding-right: 12px; border-right: 3px solid red }
            .child { padding-inline-start: inherit; border-inline-start-width: inherit; border-inline-start-style: inherit }
            </style>
            <div class="reset">a</div>
            <div dir="rtl" class="parent"><div class="child">b</div></div>
            <div dir="auto">١abc</div><div dir="auto">١אבג</div><input dir="auto" value="שלום"><input dir="auto" placeholder="Name">"#,
            sheet_model::html::Target::Append { parent: None },
        )
        .unwrap();
    d = d.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let style = |id: &str| tree.nodes[tree.by_id[id]].style.clone();
    assert_eq!(style(&d.roots[0]).margin.left, Length::ZERO);
    let child = d.index().children(&d.roots[1])[0].clone();
    let child = style(&child);
    assert_eq!((child.padding.right.clone(), child.border.right.width), (Length::px(12.0), 3.0));
    // An Arabic-Indic digit has no strong direction; the letter after it decides.
    assert_eq!(style(&d.roots[2]).direction, Direction::Ltr);
    assert_eq!(style(&d.roots[3]).direction, Direction::Rtl);
    assert_eq!(style(&d.roots[4]).direction, Direction::Rtl);
    assert_eq!(style(&d.roots[5]).direction, Direction::Ltr);
    assert!(crate::cascade::supports_matches("(border-inline: 1px solid red)"));
    assert!(crate::cascade::supports_matches("(border-block-start: 2px dashed blue)"));

    let mut d = Document::empty("d", "D", 0.0);
    let import = d.import_html("<p style='unicode-bidi:bidi-override'><span style='unicode-bidi:inherit'>a</span><span>b</span></p>", sheet_model::html::Target::Append { parent: None }).unwrap();
    d = d.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let kids = d.index().children(&d.roots[0]).to_vec();
    let bidi = |id: &str| tree.nodes[tree.by_id[id]].style.unicode_bidi;
    assert_eq!((bidi(&kids[0]), bidi(&kids[1])), (crate::style::UnicodeBidi::BidiOverride, crate::style::UnicodeBidi::Normal));
}

#[test]
fn background_repeat_reaches_the_computed_style_per_layer() {
    use crate::style::BackgroundRepeat::{self, NoRepeat, Repeat, RepeatX, RepeatY};

    fn effects(html: &str) -> crate::style::EffectsStyle {
        let base = Document::empty("r", "Repeat", 0.0);
        let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let d = base.apply(&sheet_model::Transaction::new("Repeat", plan.operations)).expect("insert").document;
        let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
        let id = d.roots[0].as_str();
        tree.nodes[tree.by_id[id]].style.effects.as_deref().cloned().unwrap_or_default()
    }

    let one = effects("<div style='background-image:linear-gradient(red,blue),linear-gradient(blue,red);background-size:40px 40px;background-repeat:no-repeat'>");
    assert_eq!(one.background_repeat, [NoRepeat]);
    assert_eq!(one.background_repeat_for(0), NoRepeat);
    assert_eq!(one.background_repeat_for(1), NoRepeat, "one keyword covers every layer, as `background-size` does");

    let per_layer = effects("<div style='background-image:linear-gradient(red,blue),linear-gradient(blue,red);background-repeat:no-repeat, repeat-y'>");
    assert_eq!(per_layer.background_repeat, [NoRepeat, RepeatY]);
    assert_eq!(per_layer.background_repeat_for(2), NoRepeat, "the list cycles across extra layers");

    let across = effects("<div style='background-repeat:repeat-x'>");
    assert_eq!(across.background_repeat, [RepeatX]);
    assert_eq!(across.background_repeat_for(0).tiles(), (true, false));

    let two_values = effects("<div style='background-repeat:no-repeat repeat'>");
    assert_eq!(two_values.background_repeat, [RepeatY], "`no-repeat repeat` is no tile across, tiles down");

    let spaced = effects("<div style='background-repeat:space round'>");
    assert_eq!(spaced.background_repeat, [Repeat], "space and round tile like repeat rather than dropping the layer");

    let shorthand = effects("<div style='background:url(/api/asset/logo) no-repeat 40px 40px/40px 40px'>");
    assert_eq!(shorthand.background_repeat, [NoRepeat], "the `background` shorthand carries background-repeat");

    for style in ["background-repeat:No-Repeat", "background:url(/api/asset/logo) No-Repeat"] {
        assert_eq!(effects(&format!("<div style='{style}'>")).background_repeat, [NoRepeat], "keywords ignore case");
    }

    let tiled = effects("<div style='background-image:linear-gradient(red,blue)'>");
    assert!(tiled.background_repeat.is_empty());
    assert_eq!(tiled.background_repeat_for(0), Repeat, "an unset layer tiles, as CSS does");

    let invalid = effects("<div style='background-repeat:potato'>");
    assert_eq!(invalid.background_repeat, [] as [BackgroundRepeat; 0], "an unknown keyword is not a declaration");
}

#[test]
fn background_repeat_resets_inherits_and_keeps_its_layer() {
    use crate::style::BackgroundRepeat::{NoRepeat, Repeat};
    let base = Document::empty("r", "Repeat", 0.0);
    let html = "<style>.a{background-repeat:no-repeat}.b{background:linear-gradient(red,blue) repeat}\
        @supports (background-repeat:no-repeat){.s{background-repeat:no-repeat}}\
        @supports (background-repeat:potato){.t{background-repeat:no-repeat}}</style>\
        <div class='a b'></div><div class='a'><p style='background-repeat:inherit'></p><p></p></div>\
        <div style='background-image:none,linear-gradient(red,blue);background-repeat:no-repeat,repeat'></div>\
        <div class='s'></div><div class='t'></div>";
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let d = base.apply(&sheet_model::Transaction::new("Repeat", plan.operations)).expect("insert").document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let repeat = |id: &str| tree.nodes[tree.by_id[id]].style.effects.as_deref().map_or(Repeat, |e| e.background_repeat_for(0));
    assert_eq!(repeat(&plan.roots[0]), Repeat, "the shorthand resets an earlier rule");
    let kids = d.index().children(&plan.roots[1]).to_vec();
    assert_eq!((repeat(&kids[0]), repeat(&kids[1])), (NoRepeat, Repeat), "only an explicit inherit copies the parent");
    assert_eq!(repeat(&plan.roots[2]), Repeat, "`none` still takes the first entry of the list");
    assert_eq!((repeat(&plan.roots[3]), repeat(&plan.roots[4])), (NoRepeat, Repeat), "@supports knows the property");
    assert!(!crate::style::unrendered_property("background-repeat"));

    let mut plain = Document::empty("p", "Plain", 0.0);
    let plan = plain.import_html("<div style='background:#fff'></div>", sheet_model::html::Target::Append { parent: None }).expect("markup");
    plain = plain.apply(&sheet_model::Transaction::new("Plain", plan.operations)).expect("insert").document;
    let tree = StyledTree::build(&plain, &plain.roots, Env { viewport: (800.0, 600.0) });
    assert!(tree.nodes[tree.by_id[&plain.roots[0]]].style.effects.is_none(), "a plain background is not an effect");
}

/// The computed style of the one box `html` creates.
/// The units of 16px text in an 800×600 window.
const UNITS: crate::length::Units = crate::length::Units { em: 16.0, rem: 16.0, vw: 800.0, vh: 600.0 };

fn tile_size(css: &str) -> crate::paint::TileSize {
    crate::paint::TileSize::parse(css, &UNITS).expect(css)
}

#[test]
fn a_pseudo_element_in_a_selector_list_leaves_the_other_selectors_working() {
    let applies = |selector: &str| style_of(&format!("<style>{selector} {{ box-sizing:border-box }}</style><nav class='card'></nav>")).box_sizing_border;
    for selector in [
        "*, *::before, *::after", "*, ::before, ::after", "*, :before, :AFTER", "::selection, .card",
        "nav, input::placeholder, input::-webkit-search-cancel-button", ".card, ::-webkit-slider-thumb:hover",
        ".card, x-tab::part(label active), ::slotted( img )", ".card, ::part(label):hover::before, ::before::marker",
        ".card, ::cue, ::cue(b), ::highlight(found)", ".card, ::part(-label --1), ::highlight(-found)",
        r".card, ::part(\31 ), ::part(a \31 b -\31), ::highlight(\61 bc)", ".card, ::part(a):disabled",
        ".card, ::file-selector-button:not(:hover)",
    ] {
        assert!(applies(selector), "{selector}");
    }
    // A pseudo-element's own styles never reach the layer, and an invalid selector drops its list.
    for selector in [
        ".card::before", "::after", ".card, .card::sparkle", ".card, ::-moz-focus-inner", ".card, ::before .icon",
        ".card, ::before.icon", ".card, .card::", ".card, .card:sparkle",
        ".card, ::before::before", ".card, ::before::after", ".card, ::placeholder::before", ".card, ::part(a)::part(b)",
        ".card, ::before:hover", ".card, ::part(a):first-child", ".card, ::part(a):not(.b)",
        ".card, ::part", ".card, ::part()", ".card, ::part(1)", ".card, ::part(-)", ".card, ::part(-1)",
        r".card, ::part(1\31)", ".card, ::part(a):disabled(x)", ".card, ::part(a):has(.b)", ".card, ::part(a):not(:has(.b))", ".card, .x:disabled(x)", ".card, .x:has",
        ".card, ::before(x)", ".card, ::before()", ".card, ::slotted(a b)", ".card, ::slotted(a, b)",
        ".card, ::highlight(-)", ".card, ::highlight(-1)", ".card, ::highlight(a b)", ".card, ::cue()", ".card, ::-webkit-thumb(x)",
    ] {
        assert!(!applies(selector), "{selector}");
    }
    // Too deep for any real selector, and enough to run out of stack.
    for open in [":not(", "::slotted("] {
        let selector = format!(".card, {}a{}", open.repeat(4096), ")".repeat(4096));
        assert!(!applies(&selector), "{open}");
    }
    assert!(applies(&format!(".card{}.b{}", ":not(:not(".repeat(4) + ":not(", ")".repeat(9))));
    // Exports read "not fully understood" as a reason to keep a rule and its images.
    assert!(crate::selector::parse_list("*, *::before").is_none());
    assert!(!crate::cascade::supports_matches("selector(::before)"));
}

fn style_of(html: &str) -> crate::style::ComputedStyle {
    let mut d = Document::empty("d", "D", 0.0);
    let import = d.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    d = d.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    (*tree.nodes[tree.by_id[d.roots[0].as_str()]].style).clone()
}

#[test]
fn placed_boxes_share_computed_values_but_keep_their_own_geometry_and_edits() {
    use std::sync::Arc;
    let doc = Document::empty("d", "Frames", 0.);
    let html = "<style>main{position:absolute;background:var(--ink,red);padding:9px;border-radius:4px}</style>
        <main style='left:12px;width:200px'><p>First</p></main>
        <main style='left:48px;width:80px'><p>Second</p></main>
        <main style='left:72px;width:80px;--ink:blue'></main>";
    let ops = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("frames");
    let doc = doc.apply(&sheet_model::Transaction::new("Frames", ops.operations)).expect("insert").document;
    let tree = StyledTree::build(&doc, &doc.roots, Env { viewport: (800., 600.) });
    let frames: Vec<_> = tree.nodes.iter().filter(|n| n.tag() == Some("main")).map(|n| &n.style).collect();
    assert_eq!(frames.len(), 3);
    assert_ne!(frames[0].inset, frames[1].inset);
    assert_ne!(frames[0].width, frames[1].width);
    assert!(Arc::ptr_eq(&frames[0].properties, &frames[1].properties));
    assert!(!Arc::ptr_eq(&frames[1].properties, &frames[2].properties));
    assert_eq!(frames[2].background_color.to_hex(), "#0000ff");
    let mut copy = (**frames[1]).clone();
    copy.padding.left = Length::px(30.);
    assert_eq!(frames[0].padding.left, Length::px(9.));
    assert_eq!(frames[1].padding.left, Length::px(9.));
    assert_eq!(copy.padding.left, Length::px(30.));
}

#[test]
fn escapes_and_spaces_in_a_selector_mean_what_they_do_in_a_browser() {
    let applies = |selector: &str, html: &str| {
        let mut d = Document::empty("d", "D", 0.0);
        let html = format!("<style>{selector} {{ box-sizing:border-box }}</style>{html}");
        let import = d.import_html(&html, sheet_model::html::Target::Append { parent: None }).unwrap();
        d = d.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
        let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
        tree.nodes.iter().any(|n| n.tag() == Some("nav") && n.style.box_sizing_border)
    };
    for (selector, html) in [
        (r".\32xl\:flex", "<nav class='2xl:flex'></nav>"), (r".w-1\/2", "<nav class='w-1/2'></nav>"),
        (r".p-\[calc\(1px\)\]", "<nav class='p-[calc(1px)]'></nav>"), (r".\31 0", "<nav class='10'></nav>"),
        (r".c\000061rd", "<nav class='card'></nav>"), (r".caf\E9", "<nav class='café'></nav>"), (r"#\31 a", "<nav id='1a'></nav>"),
        (r"nav:not(.\))", "<nav></nav>"), (r"nav:not(.\()", "<nav></nav>"),
        (r".\31  nav", "<div class='1'><nav></nav></div>"), (".a \n\t  nav", "<div class='a'><nav></nav></div>"),
        ("nav[title='a  b']", "<nav title='a  b'></nav>"),
    ] {
        assert!(applies(selector, html), "{selector}");
    }
    assert!(!applies("nav[title='a b']", "<nav title='a  b'></nav>"));
    assert!(!applies(r".\31 nav", "<div class='1'><nav></nav></div>"), "one space only ends the escape");
    // A line ending of two characters is one space, and a no-break space is part of a name.
    assert!(applies(".c\\61\r\nrd", "<nav class='card'></nav>"));
    assert!(applies(".a\u{a0}b", "<nav class='a\u{a0}b'></nav>") && applies(".\\31\u{a0}b", "<nav class='1\u{a0}b'></nav>"));
    assert!(!applies("nav\\ ", "<nav></nav>"), "a name cut short must not match everything");
    assert!(!applies("nav[title='a\nb']", "<nav title='a\nb'></nav>"), "a line break ends a quoted value early");
}

#[test]
fn repeating_gradients_keep_their_repeat_flag() {
    let style = style_of(
        r#"<div style="background-image:repeating-linear-gradient(90deg,#111 0 10px,#fff 10px 20px),repeating-radial-gradient(circle at 50% 50%,#111 0 6px,#fff 6px 14px)"></div>"#,
    );
    let images = style.background_images();
    assert_eq!(images.len(), 2);
    assert!(matches!(images[0], crate::paint::Image::Linear { repeating: true, .. }), "{images:?}");
    assert!(matches!(images[1], crate::paint::Image::Radial { repeating: true, .. }), "{images:?}");
}

#[test]
fn one_background_size_covers_every_background_layer() {
    // CSS repeats the `background-size` list across layers: one size applies to both.
    let style = style_of(
        r#"<div style="background-image:linear-gradient(90deg,#2563eb 3px,transparent 3px),linear-gradient(#22c55e 3px,transparent 3px);background-size:20px 20px"></div>"#,
    );
    let effects = style.effects.as_deref().expect("background layers");
    assert_eq!([0, 1].map(|i| effects.background_size_for(i).cloned()), [Some(tile_size("20px 20px")), Some(tile_size("20px 20px"))]);
}

#[test]
fn a_background_size_list_cycles_across_extra_layers() {
    let style = style_of(
        r#"<div style="background-image:linear-gradient(#111,#111),linear-gradient(#222,#222),linear-gradient(#333,#333);background-size:10px 10px,30px 30px"></div>"#,
    );
    let effects = style.effects.as_deref().expect("background layers");
    let sizes = [0, 1, 2].map(|i| effects.background_size_for(i).cloned());
    assert_eq!(sizes, ["10px 10px", "30px 30px", "10px 10px"].map(|size| Some(tile_size(size))));
}

#[test]
fn attribute_bucketing_and_precomputed_sibling_positions_match_semantics() {
    let html = r#"<style>
        [data-variant="primary"] { color: #112233; }
        [data-variant="secondary"] { color: #445566; }
        div[data-size="lg"] { padding-top: 24px; }
        [data-flag] { opacity: 0.5; }
        [data-prefix^="btn-"] { letter-spacing: 2px; }
        [data-empty=""] { margin-top: 7px; }
        .list > li:nth-child(2n+1) { color: #aa0000; }
        .list > li:nth-last-child(2) { margin-bottom: 13px; }
        .mixed > :first-of-type { padding-left: 9px; }
        .mixed > :last-of-type { padding-right: 11px; }
    </style>
    <div data-variant="primary" data-size="lg" data-flag="" data-prefix="btn-ok" data-empty=""></div>
    <div data-variant="other"></div>
    <ul class="list">loose text<li>1</li>between<li>2</li><li>3</li><li>4</li></ul>
    <section class="mixed">txt<p>p1</p><span>s1</span><p>p2</p><span>s2</span><p>p3</p></section>"#;
    let base = Document::empty("d", "Index", 0.0);
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("plan");
    let d = base.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let style = |id: &str| &tree.nodes[tree.by_id[id]].style;

    let primary = &plan.roots[0];
    assert_eq!(style(primary).color.to_hex(), "#112233");
    assert_eq!(style(primary).padding.top, Length::px(24.0));
    assert!((style(primary).opacity - 0.5).abs() < 1e-6);
    assert!((style(primary).letter_spacing - 2.0).abs() < 1e-6);
    assert_eq!(style(primary).margin.top, Length::px(7.0));

    let other = &plan.roots[1];
    assert_ne!(style(other).color.to_hex(), "#112233");
    assert_ne!(style(other).color.to_hex(), "#445566");
    assert_eq!(style(other).padding.top, Length::px(0.0));
    assert!((style(other).opacity - 1.0).abs() < 1e-6);

    let list_els: Vec<_> = d.index().children(&plan.roots[2]).iter().filter(|id| d.element(id).is_some()).cloned().collect();
    assert_eq!(list_els.len(), 4);
    assert_eq!(style(&list_els[0]).color.to_hex(), "#aa0000");
    assert_ne!(style(&list_els[1]).color.to_hex(), "#aa0000");
    assert_eq!(style(&list_els[2]).color.to_hex(), "#aa0000");
    assert_eq!(style(&list_els[2]).margin.bottom, Length::px(13.0));
    assert_eq!(style(&list_els[3]).margin.bottom, Length::px(0.0));

    let mixed_els: Vec<_> = d.index().children(&plan.roots[3]).iter().filter(|id| d.element(id).is_some()).cloned().collect();
    assert_eq!(mixed_els.len(), 5);
    // p1: first-of-type only; s1: first-of-type only; p2: neither; s2: last-of-type only; p3: last-of-type only
    assert_eq!((style(&mixed_els[0]).padding.left.clone(), style(&mixed_els[0]).padding.right.clone()), (Length::px(9.0), Length::px(0.0)));
    assert_eq!((style(&mixed_els[1]).padding.left.clone(), style(&mixed_els[1]).padding.right.clone()), (Length::px(9.0), Length::px(0.0)));
    assert_eq!((style(&mixed_els[2]).padding.left.clone(), style(&mixed_els[2]).padding.right.clone()), (Length::px(0.0), Length::px(0.0)));
    assert_eq!((style(&mixed_els[3]).padding.left.clone(), style(&mixed_els[3]).padding.right.clone()), (Length::px(0.0), Length::px(11.0)));
    assert_eq!((style(&mixed_els[4]).padding.left.clone(), style(&mixed_els[4]).padding.right.clone()), (Length::px(0.0), Length::px(11.0)));
}

/// Selectors 4 §6.3: the `i` flag makes an attribute value comparison ASCII case-insensitive;
/// `s` keeps it case-sensitive. The cascade index must not bucket `i` selectors by exact value.
#[test]
fn moni60_attribute_selector_i_flag_matches_case_insensitively() {
    let html = r#"<style>
        [data-kind="Hero" i] { color: #ff0000; }
        [data-kind="Hero" s] { padding-top: 5px; }
        [data-tag~="Big" i] { margin-top: 3px; }
    </style>
    <div data-kind="hero" data-tag="small BIG"></div>
    <div data-kind="HERO"></div>
    <div data-kind="Hero" data-tag="small"></div>
    <div data-kind="hero" data-tag="small"></div>"#;
    let base = Document::empty("d", "AttrFlag", 0.0);
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("plan");
    let d = base.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let style = |id: &str| &tree.nodes[tree.by_id[id]].style;

    let lower = style(&plan.roots[0]);
    assert_eq!(lower.color.to_hex(), "#ff0000", "the i-flag selector matches a lowercase value");
    assert_eq!(lower.padding.top, Length::px(0.0), "the s flag stays case-sensitive");
    assert_eq!(lower.margin.top, Length::px(3.0), "i applies to ~= as well");

    assert_eq!(style(&plan.roots[1]).color.to_hex(), "#ff0000", "the i flag ignores case in both directions");
    assert_eq!(style(&plan.roots[2]).padding.top, Length::px(5.0), "the s flag matches the exact value");
    assert_eq!(style(&plan.roots[3]).color.to_hex(), "#ff0000");
    assert_eq!(style(&plan.roots[3]).margin.top, Length::px(0.0));
}

#[test]
fn numeric_variants_parse_like_css() {
    use crate::style::NumericVariant;
    let css = |v: &str| NumericVariant::parse(v).map(NumericVariant::css);
    assert_eq!(css("slashed-zero Tabular-Nums").as_deref(), Some("tabular-nums slashed-zero"));
    assert_eq!(css("normal").as_deref(), Some("normal"));
    // Every set of the eight keywords: it reads back as itself, or holds both of a pair and is rejected.
    let words = ["lining-nums", "oldstyle-nums", "proportional-nums", "tabular-nums", "diagonal-fractions", "stacked-fractions", "ordinal", "slashed-zero"];
    for set in 1..256usize {
        let value = (0..8).filter(|i| set >> i & 1 == 1).map(|i| words[i]).collect::<Vec<_>>().join(" ");
        let clash = (0..3).any(|pair| set >> (2 * pair) & 3 == 3);
        assert_eq!(css(&value), (!clash).then_some(value));
    }
    for invalid in ["", "tabular-nums proportional-nums", "ordinal ordinal", "normal ordinal", "tnum"] {
        assert_eq!(css(invalid), None, "{invalid:?}");
    }
}

#[test]
fn font_features_reset_parse_and_cascade_like_css() {
    // The features of a child styled `rule` by a stylesheet and `inline`, in a parent with both properties set.
    let child = |rule: &str, inline: &str| {
        let html = format!("<style>.child{{{rule}}}</style><div style=\"--bad:tnum;font-variant-numeric:tabular-nums;font-feature-settings:'kern' 0\">\
            <p class='child' style=\"{inline}\">1</p></div>");
        let base = doc();
        let plan = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("import");
        let d = base.apply(&sheet_model::Transaction::new("Import", plan.operations)).expect("apply").document;
        let tree = StyledTree::build(&d, &d.roots, Env { viewport: (640., 360.) });
        let node = tree.nodes.iter().find(|n| n.attributes.get("class").is_some_and(|c| c == "child")).expect("child");
        node.style.opentype_features().map(|f| f.to_string()).unwrap_or_default()
    };
    let inherited = "'tnum' 1, 'kern' 0";
    for (rule, inline, want) in [
        ("", "", inherited),
        ("", "font-variant-numeric:initial", "'kern' 0"),
        ("", "font-feature-settings:initial", "'tnum' 1"),
        ("", "font-variant-numeric:unset;font-feature-settings:unset", inherited),
        ("", "font-variant-numeric:inherit;font-feature-settings:inherit", inherited),
        ("", "font:16px Arial", ""),
        ("", "font:16px Arial;font-variant-numeric:ordinal", "'ordn' 1"),
        ("", "font-feature-settings:'tnum'0", "'tnum' 1, 'tnum' 0"),
        ("", "font-feature-settings:'tnum' +1, 'zero' ON,'liga'off", "'tnum' 1, 'tnum' 1, 'zero' 1, 'liga' 0"),
        ("", "font-feature-settings:'tnum' -1", inherited),
        ("", "font-feature-settings:'tnum' 1 1", inherited),
        ("", "font-feature-settings:'tnu", inherited),
        ("font-feature-settings:'zero' 1", "font-feature-settings:tnum", "'tnum' 1, 'zero' 1"),
        ("font-variant-numeric:ordinal", "font-variant-numeric:ordinal ordinal", "'ordn' 1, 'kern' 0"),
        ("font-feature-settings:'zero' 1", "font-feature-settings:var(--bad)", inherited),
    ] {
        assert_eq!(child(rule, inline), want, "[{rule}] [{inline}]");
    }
}

#[test]
fn a_span_that_drops_a_feature_gets_the_shapers_default_back() {
    use crate::style::ComputedStyle;
    let mut base = ComputedStyle::root();
    let span = base.clone();
    for (tag, default) in [("curs", 1), ("rclt", 1), ("rvrn", 1), ("kern", 1), ("tnum", 0), ("zero", 0)] {
        base.font_features = Some(format!("'{tag}' {}", 1 - default).into());
        assert_eq!(span.opentype_features_over(&base).as_deref(), Some(format!("'{tag}' {default}").as_str()));
    }
}

#[test]
fn gradients_mix_in_the_space_they_name_and_colors_mix_with_clear() {
    use crate::paint::{HueArc, Image, Reach, Space, parse_image};
    let space = |css: &str| match parse_image(css, &UNITS) {
        Some(Image::Linear { stops, .. } | Image::Radial { stops, .. } | Image::Conic { stops, .. }) => stops.space,
        other => panic!("{css}: {other:?}"),
    };
    assert_eq!(space("linear-gradient(90deg, red, blue)"), Space::Srgb);
    assert_eq!(space("linear-gradient(in oklab 90deg, red, blue)"), Space::Oklab);
    assert_eq!(space("linear-gradient(90deg in oklch longer hue, red, blue)"), Space::Oklch(HueArc::Longer));
    assert_eq!(space("conic-gradient(in oklab from 45deg at 50% 50%, red, blue)"), Space::Oklab);
    let Some(Image::Radial { reach, circle, center, .. }) = parse_image("radial-gradient(circle farthest-corner at 20% 30% in oklab, red, blue)", &UNITS) else { panic!("radial") };
    assert_eq!((circle, center, reach), (true, [0.2, 0.3], Reach::FarthestCorner));
    let color = |css: &str| crate::color::parse_color(css).expect(css).resolve(Rgba::BLACK);
    let faded = color("color-mix(in oklab, #ff8000 40%, transparent)");
    assert_eq!((faded.to_hex()[..7].to_owned(), (faded.a * 100.0).round()), ("#ff8000".to_owned(), 40.0));
}

#[test]
fn text_details_inherit_and_plain_text_carries_none() {
    use crate::style::{LineStyle, WordBreak, Writing};
    let base = Document::empty("d", "D", 0.0);
    let html = r##"<div style="text-indent:2em;word-spacing:3px;overflow-wrap:anywhere;writing-mode:vertical-rl;-webkit-text-stroke:2px #ff0000;text-wrap:balance">
        <p style="text-decoration:underline wavy #0000ff 3px;text-underline-offset:4px">a</p></div>
        <p style="text-decoration:underline">b</p>
        <p style="color:#123456;-webkit-text-fill-color:transparent">c</p>
        <p style="color:#123456;-webkit-text-fill-color:transparent;background:linear-gradient(red,blue);-webkit-background-clip:text">d</p>"##;
    let import = base.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let d = base.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let style = |id: &str| tree.nodes[tree.by_id[id]].style.clone();
    let child = d.index().children(&d.roots[0])[0].clone();
    let child = style(&child);
    let text = child.text.as_deref().expect("details");
    assert_eq!((text.indent.fixed(), text.word_spacing, text.stroke_width), (Some(32.0), 3.0, 2.0));
    assert_eq!((text.breaks, text.writing, text.balance), (WordBreak::Anywhere, Writing::VerticalRl, true));
    assert_eq!((text.line.style, text.line.thickness, text.line.offset), (LineStyle::Wavy, Some(3.0), Some(4.0)));
    assert!(style(&d.roots[1]).text.is_none() && style(&d.roots[1]).underline);
    // Clear text shows only when a background fills it.
    assert!(style(&d.roots[2]).color.is_visible());
    assert!(!style(&d.roots[3]).color.is_visible() && style(&d.roots[3]).clips_to_text());
}

#[test]
fn effects_inherit_when_told_to_and_supports_knows_them() {
    use crate::paint::{Blend, Mix};
    let base = Document::empty("d", "D", 0.0);
    let html = r##"<div style="mix-blend-mode:hue;outline:2px solid red;clip-path:circle(40%);background-position:right 4px top 2px">
        <p style="mix-blend-mode:inherit;outline-width:inherit;clip-path:inherit;background-position:inherit"></p><p></p></div>"##;
    let import = base.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let d = base.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let effects = |id: &str| tree.nodes[tree.by_id[id]].style.effects.clone();
    let parent = effects(&d.roots[0]).expect("effects");
    let kids = d.index().children(&d.roots[0]).to_vec();
    let child = effects(&kids[0]).expect("inherited");
    assert_eq!((child.blend, child.outline.width), (Blend::Mixed(Mix::Hue), 2.0));
    assert!(child.clip.is_some() && child.clip == parent.clip && child.background_position == parent.background_position);
    assert!(effects(&kids[1]).is_none(), "nothing is inherited by itself");
    for (property, good, bad) in [
        ("mix-blend-mode", "hue", "blur"), ("clip-path", "circle(40%)", "circle"), ("mask-image", "linear-gradient(red, blue)", "red"),
        ("background-position", "right 4px top 2px", "middle"), ("mask-repeat", "no-repeat", "never"), ("outline-style", "dashed", "red"),
        ("outline-offset", "-2px", "far"), ("writing-mode", "vertical-rl", "down"), ("overflow-wrap", "anywhere", "always"),
    ] {
        assert!(crate::cascade::supports_declaration(property, good), "{property}: {good}");
        assert!(!crate::cascade::supports_declaration(property, bad), "{property}: {bad}");
    }
}

#[test]
fn text_details_reset_separately_and_keep_percentages() {
    use crate::style::WordBreak;
    let base = Document::empty("d", "D", 0.0);
    let html = r##"<div style="writing-mode:vertical-rl;word-spacing:3px;word-break:break-all;overflow-wrap:normal;text-indent:calc(10% + 4px)">
        <p style="writing-mode:initial;word-spacing:initial;word-break:normal;text-indent:initial">a</p><p style="writing-mode:unset;word-spacing:inherit">b</p></div>"##;
    let import = base.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let d = base.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let text = |id: &str| tree.nodes[tree.by_id[id]].style.text.clone();
    let parent = text(&d.roots[0]).expect("details");
    assert_eq!((parent.wrapping(), parent.indent_in(200.0)), (WordBreak::Anywhere, 24.0));
    let kids = d.index().children(&d.roots[0]).to_vec();
    assert_eq!(text(&kids[0]), None);
    assert_eq!(text(&kids[1]), Some(parent));
}

#[test]
fn outlines_masks_clips_and_mixed_colors_follow_css_defaults() {
    use crate::color::parse_color;
    use crate::paint::{ClipRadius, ClipShape};
    let base = Document::empty("d", "D", 0.0);
    let html = r##"<style>.masked{mask-size:10px} p.masked{mask:linear-gradient(red,blue)}</style><p style="color:#ff0000;outline-style:solid"></p>
        <p style="color:#ff0000;background-image:linear-gradient(red,blue);outline-width:2px;outline-style:solid"></p>
        <p class="masked"></p>
        <p style="mask-image:none,linear-gradient(black,black);clip-path:circle(farthest-side at 25% 50%)"></p>"##;
    let import = base.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let d = base.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let effects = |i: usize| tree.nodes[tree.by_id[&d.roots[i]]].style.effects.clone().expect("effects");
    let red = Rgba::rgb8(255, 0, 0);
    assert_eq!((effects(0).outline.used_width(), effects(0).outline.color), (3.0, red));
    assert_eq!((effects(1).outline.used_width(), effects(1).outline.color), (2.0, red));
    assert_eq!(effects(2).mask_size, [crate::paint::TileSize::AUTO]);
    assert_eq!(effects(3).mask_layers, [1]);
    assert!(matches!(effects(3).clip, Some(ClipShape::Ellipse { radii: [ClipRadius::FarthestSide, _], .. })));
    let mix = |css: &str| parse_color(css).map(|c| c.resolve(Rgba::BLACK).to_hex());
    assert_eq!(mix("color-mix(in srgb-linear, black, white)").as_deref(), Some("#bcbcbc"));
    assert_eq!(mix("color-mix(in oklch, #ff0000, #0000ff)").as_deref(), Some("#ba00c2"));
    assert_eq!(mix("color-mix(in hsl, red, blue)"), None);
    assert!(crate::cascade::supports_declaration("background-blend-mode", "multiply, screen"));
    assert!(!crate::cascade::supports_declaration("mix-blend-mode", "multiply, screen"));
}

#[test]
fn gradients_mix_in_lab_and_lch_themselves() {
    use crate::color::{ColorValue, Rgba};
    use crate::paint::{HueArc, Image, Space, parse_image};
    let space = |css: &str| match parse_image(css, &UNITS) {
        Some(Image::Linear { stops, .. }) => stops.space,
        other => panic!("{css}: {other:?}"),
    };
    assert_eq!(space("linear-gradient(in lab, red, blue)"), Space::Lab);
    assert_eq!(space("linear-gradient(in lch longer hue, red, blue)"), Space::Lch(HueArc::Longer));
    let near = |c: Rgba, want: [f32; 3]| [c.r, c.g, c.b].iter().zip(want).all(|(a, b)| (a * 255.0 - b).abs() < 2.0);
    // As Chromium mixes them.
    let mixed = |css: &str| match crate::color::parse_color(css) {
        Some(ColorValue::Rgba(c)) => c,
        other => panic!("{css}: {other:?}"),
    };
    let gray = mixed("color-mix(in lab, black, white)");
    assert!(near(gray, [119.0; 3]), "{gray:?}");
    let same = mixed("color-mix(in lch, #4080c0, #4080c0)");
    assert!(near(same, [64.0, 128.0, 192.0]), "{same:?}");
    assert_ne!(mixed("color-mix(in lab, red, blue)").to_hex(), mixed("color-mix(in oklab, red, blue)").to_hex());
}

#[test]
fn svg_lengths_without_a_unit_are_pixels_and_children_measure_from_them() {
    let doc = Document::empty("svg", "Svg", 0.);
    let html = "<svg><text font-size='60' letter-spacing='4'><tspan font-size='2em'>X</tspan></text><text font-size='60' style='font-size:20px'>Y</text></svg><p style='font-size:60'>Z</p>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Svg", plan.operations)).expect("insert").document;
    let tree = StyledTree::build(&doc, &doc.roots, Env { viewport: (640., 360.) });
    let sizes: Vec<_> = tree.nodes.iter().filter(|n| matches!(n.tag(), Some("text" | "tspan" | "p"))).map(|n| (n.style.font_size, n.style.letter_spacing)).collect();
    assert_eq!(sizes, [(60.0, 4.0), (120.0, 4.0), (20.0, 0.0), (16.0, 0.0)]);
}

#[test]
fn new_shorthands_and_longhands_keep_to_what_they_set() {
    use crate::ComputedStyle;
    use crate::cascade::supports_declaration;
    use crate::style::WhiteSpace;
    assert!(supports_declaration("mask-image", "none, linear-gradient(black, black)"));
    assert!(supports_declaration("-webkit-mask-image", "none"));
    assert!(!supports_declaration("mask-image", "none, nonsense"));
    let doc = Document::empty("css", "Css", 0.);
    let html = "<div style='color:red;mask:linear-gradient(black,black) 0 0/10px 10px;-webkit-text-stroke:2px blue'>\
        <div style='color:lime;mask:inherit;-webkit-text-stroke:inherit'>A</div></div>\
        <p style='white-space:nowrap;text-wrap-style:balance'>B</p><p style='white-space:pre-wrap;text-wrap-style:balance'>C</p>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Css", plan.operations)).expect("insert").document;
    let tree = StyledTree::build(&doc, &doc.roots, Env { viewport: (640., 360.) });
    let styles: Vec<_> = tree.nodes.iter().filter(|n| matches!(n.tag(), Some("div" | "p"))).map(|n| n.style.clone()).collect();
    let [outer, inner, line, kept] = &styles[..] else { panic!("four elements") };
    let mask = |s: &ComputedStyle| s.effects.as_deref().map(|fx| (fx.mask_images.clone(), fx.mask_size.clone()));
    assert_eq!(mask(inner), mask(outer));
    assert_eq!(mask(inner).map(|(images, _)| images.len()), Some(1));
    assert_eq!(inner.text, outer.text);
    assert_eq!((line.white_space, kept.white_space), (WhiteSpace::NoWrap, WhiteSpace::PreWrap));
    assert!([line, kept].iter().all(|s| s.text.as_deref().is_some_and(|t| t.balance)));
}

#[test]
fn initial_wrapping_inherited_outlines_and_clear_hues_resolve() {
    use crate::color::{ColorValue, parse_color};
    use crate::style::WhiteSpace;
    let doc = Document::empty("css", "Css", 0.);
    let html = "<div style='white-space:nowrap;color:red'><p style='text-wrap:initial'>A</p><p style='text-wrap-mode:initial'>B</p><p>C</p>\
        <p style='color:blue;outline-color:inherit;outline-width:2px;outline-style:solid'>D</p></div>\
        <div style='outline:1px solid lime'><p style='outline-color:inherit;outline-width:2px;outline-style:solid'>E</p></div>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&sheet_model::Transaction::new("Css", plan.operations)).expect("insert").document;
    let tree = StyledTree::build(&doc, &doc.roots, Env { viewport: (640., 360.) });
    let styles: Vec<_> = tree.nodes.iter().filter(|n| n.tag() == Some("p")).map(|n| n.style.clone()).collect();
    assert_eq!(styles.iter().map(|s| s.white_space).collect::<Vec<_>>()[..4], [WhiteSpace::Normal, WhiteSpace::Normal, WhiteSpace::NoWrap, WhiteSpace::NoWrap]);
    let outline = |i: usize| styles[i].effects.as_deref().map(|fx| fx.outline.color.to_hex());
    assert_eq!((outline(3).as_deref(), outline(4).as_deref()), (Some("#ff0000"), Some("#00ff00")));
    let Some(ColorValue::Rgba(mixed)) = parse_color("color-mix(in oklch, red, #0000ff00)") else { panic!("a color") };
    let Some(ColorValue::Rgba(solid)) = parse_color("color-mix(in oklch, red, blue)") else { panic!("a color") };
    let hue = |c: Rgba| { let [_, a, b] = c.to_oklab(); b.atan2(a).to_degrees() };
    assert!((hue(mixed) - hue(solid)).abs() < 3.0, "{} and {}", hue(mixed), hue(solid));
    assert_eq!(mixed.a, 0.5);
}

#[test]
fn transform_origin_keeps_its_depth_apart_from_its_position() {
    let origin = |value: &str| style_of(&format!("<div style='transform:rotate(9deg);transform-origin:{value}'></div>")).transform_origin();
    assert_eq!(origin("50% 50% 0"), origin("center"));
    assert_eq!(origin("top left 4px"), origin("0% 0%"));
    assert_eq!(origin("10px 20px 0"), origin("10px 20px"));
    assert_eq!(origin("10px 20px 30%"), origin("center"), "a percentage is not a depth");
}

#[test]
fn background_shorthand_inherits_its_size_and_drops_invalid_values() {
    let base = Document::empty("b", "Background", 0.0);
    let html = "<style>.size{background-size:20px}.reset{background:inherit}.bad{background:bogus}\
        .late{background:var(--late)}.image{background-image:linear-gradient(red,blue)}</style>\
        <div style='background:linear-gradient(red,blue) 0 0/30px'><p class='size reset'></p><p class='size reset image'></p></div>\
        <div class='size bad image'></div><div class='size late image' style='--late:bogus'></div>";
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    let d = base.apply(&sheet_model::Transaction::new("Background", plan.operations)).expect("insert").document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let effects = |id: &str| tree.nodes[tree.by_id[id]].style.effects.clone().expect("effects");
    let size = |id: &str| effects(id).background_size_for(0).cloned();
    let kids = d.index().children(&plan.roots[0]).to_vec();
    assert_eq!(effects(&kids[0]).background_images, effects(&plan.roots[0]).background_images);
    assert_eq!((size(&kids[0]), size(&kids[1])), (Some(tile_size("30px")), Some(tile_size("30px"))), "inherit copies the parent's size");
    assert_eq!(size(&plan.roots[1]), Some(tile_size("20px")), "an invalid shorthand resets nothing");
    assert!(size(&plan.roots[2]).is_none_or(|size| size == crate::paint::TileSize::AUTO), "one its variables make invalid is unset");

    for good in ["#fff", "NONE", "0 0", "url(/a/b.png) No-Repeat center / COVER, #fff", "linear-gradient(red, blue) 0 0/20px 20px",
        "url(a) right 4px top 2px fixed padding-box", "repeating-conic-gradient(red, blue 10%), lab(50% 0 0)", "calc(100% - 4px) min(1px, 2px) red"] {
        assert!(crate::shorthand::valid_background(good), "{good}");
    }
    for bad in ["", "bogus", "red bogus", "red, url(a)", "red blue", "url(a) / 20px", "url(a) 0 0 /", "url(a) url(b)", "10bogus", "url(a),"] {
        assert!(!crate::shorthand::valid_background(bad), "{bad}");
    }
}

#[test]
fn corners_keep_both_radii_through_shorthands_and_longhands() {
    let px = Length::px;
    let ellipses = style_of(r#"<div style="border-radius:10px 20% 30px / 5px 15px"></div>"#).radius.clone();
    assert_eq!(ellipses, [[px(10.0), px(5.0)], [Length::pct(20.0), px(15.0)], [px(30.0), px(5.0)], [Length::pct(20.0), px(15.0)]]);
    let four = style_of(r#"<div style="border-radius:1px 2px 3px 4px/5px 6px 7px 8px"></div>"#).radius.clone();
    assert_eq!(four, [[px(1.0), px(5.0)], [px(2.0), px(6.0)], [px(3.0), px(7.0)], [px(4.0), px(8.0)]]);

    // One radius is a round corner, and what CSS can't read leaves the corner as it was.
    let mixed = style_of(
        r#"<div style="border-radius:9px;border-top-left-radius:50% 25%;border-top-right-radius:4px;border-bottom-right-radius:-3px;border-bottom-left-radius:1px 2px 3px"></div>"#,
    )
    .radius.clone();
    assert_eq!(mixed, [[Length::pct(50.0), Length::pct(25.0)], [px(4.0), px(4.0)], [px(9.0), px(9.0)], [px(9.0), px(9.0)]]);

    for (value, longhands) in [
        ("6px 12px", ["6px", "12px", "6px", "12px"]),
        ("10px / 5px", ["10px 5px"; 4]),
        ("50% 20px / 10px", ["50% 10px", "20px 10px", "50% 10px", "20px 10px"]),
        ("calc(1px + 2px) / var(--r)", ["calc(1px + 2px) var(--r)"; 4]),
    ] {
        let mut into = Vec::new();
        crate::shorthand::expand_into("border-radius", value, |k, v| into.push((k.to_owned(), v.to_owned())));
        assert_eq!(into, crate::shorthand::expand("border-radius", value), "{value}");
        assert_eq!(into.iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), longhands, "{value}");
    }
    for bad in ["1px 2px 3px 4px 5px", "1px / 2px / 3px", "4px /", "/ 4px"] {
        assert_eq!(style_of(&format!(r#"<div style="border-radius:{bad}"></div>"#)).radius, [const { [Length::ZERO; 2] }; 4], "{bad}");
    }

    let clip = style_of(r#"<div style="clip-path:inset(1px 2px round 20px / 10px)"></div>"#);
    let clip = clip.effects.as_deref().and_then(|fx| fx.clip.clone());
    let Some(crate::paint::ClipShape::Inset(sides, radii)) = clip else { panic!("{clip:?}") };
    assert_eq!((sides, radii), ([px(1.0), px(2.0), px(1.0), px(2.0)], [(); 4].map(|_| [px(20.0), px(10.0)])));
}

/// Every name of a corner's radius, with the corner it is in text that runs to the right.
const RADII: [(&str, usize); 8] = [
    ("border-top-left-radius", 0), ("border-top-right-radius", 1), ("border-bottom-right-radius", 2), ("border-bottom-left-radius", 3),
    ("border-start-start-radius", 0), ("border-start-end-radius", 1), ("border-end-end-radius", 2), ("border-end-start-radius", 3),
];

#[test]
fn a_longhand_counts_over_the_shorthand_beside_it_whatever_their_names() {
    let px = Length::px;
    // As a rule and inline: both keep their declarations by name.
    let both = |css: &str| [style_over(css, ""), style_over("", css)];
    for (longhand, corner) in RADII {
        for style in both(&format!("border-radius:20px / 8px;{longhand}:0")) {
            assert_eq!(style.radius, std::array::from_fn(|i| if i == corner { [Length::ZERO; 2] } else { [px(20.0), px(8.0)] }), "{longhand}");
        }
    }
    for style in both("gap:1px;column-gap:2px;border:5px solid red;border-width:6px;border-bottom-width:7px;border-color:red;border-bottom-color:#00f") {
        assert_eq!((style.row_gap.clone(), style.column_gap.clone()), (px(1.0), px(2.0)));
        assert_eq!([style.border.top.width, style.border.bottom.width], [6.0, 7.0]);
        assert_eq!([style.border.top.color.to_hex(), style.border.bottom.color.to_hex()], ["#ff0000", "#0000ff"]);
    }
}

#[test]
fn a_radius_css_cannot_read_leaves_the_one_before_it() {
    let px = Length::px;
    let ellipse = [px(20.0), px(8.0)];
    for (longhand, corner) in RADII {
        for bad in ["invalid", "-3px", "1px 2px 3px", "auto"] {
            let css = format!("border-radius:20px / 8px;{longhand}:{bad}");
            for style in [style_over(&css, ""), style_over("", &css), style_over("border-radius:20px / 8px", &format!("{longhand}:{bad}"))] {
                assert_eq!(style.radius, [(); 4].map(|_| ellipse.clone()), "{longhand}: {bad}");
            }
            assert_eq!(style_over(&format!("{longhand}:5px"), &format!("{longhand}:{bad}")).radius[corner], [px(5.0), px(5.0)], "{longhand}: {bad}");
        }
    }
    for bad in ["invalid", "9px invalid", "9px / -1px", "1px 2px 3px 4px 5px"] {
        assert_eq!(style_over("border-radius:20px / 8px", &format!("border-radius:{bad}")).radius, [(); 4].map(|_| ellipse.clone()), "no corner of {bad} counts");
    }
    // One that only its variable makes invalid is `unset`, and words every property takes are valid.
    for value in ["var(--r)", "initial", "UNSET"] {
        for name in ["border-radius", "border-top-left-radius"] {
            assert_eq!(style_over("--r:invalid;border-radius:20px / 8px", &format!("{name}:{value}")).radius[0], [Length::ZERO; 2], "{name}: {value}");
        }
    }
}

#[test]
fn linear_gradients_turn_to_the_corner_of_their_box() {
    use crate::paint::{Image, LinearDirection};
    use std::f32::consts::{FRAC_PI_2, PI};
    let direction = |given: &str| {
        let style = style_of(&format!(r#"<div style="background-image:linear-gradient({given} red, blue)"></div>"#));
        match style.background_images() {
            [Image::Linear { direction, stops, .. }] => {
                assert_eq!(stops.list.len(), 2, "{given}");
                *direction
            }
            other => panic!("{given}: {other:?}"),
        }
    };
    for (given, angle, line) in [
        ("to top,", 0.0, (0.0, -1.0)), ("to bottom,", PI, (0.0, 1.0)), ("to left,", -FRAC_PI_2, (-1.0, 0.0)), ("to right,", FRAC_PI_2, (1.0, 0.0)),
        ("", PI, (0.0, 1.0)), ("90deg,", FRAC_PI_2, (1.0, 0.0)),
    ] {
        let direction = direction(given);
        assert_eq!(direction, LinearDirection::Angle(angle), "{given}");
        assert_eq!(direction.resolve(300.0, 70.0), line, "{given}");
    }
    let hypot = 300f32.hypot(100.0);
    for (given, right, bottom, line) in [
        ("to top right,", true, false, (100.0, -300.0)), ("to right top,", true, false, (100.0, -300.0)),
        ("to bottom right,", true, true, (100.0, 300.0)), ("to left bottom,", false, true, (-100.0, 300.0)), ("to top left,", false, false, (-100.0, -300.0)),
    ] {
        let direction = direction(given);
        assert_eq!(direction, LinearDirection::Corner { right, bottom }, "{given}");
        let (dx, dy) = direction.resolve(300.0, 100.0);
        assert!((dx - line.0 / hypot).abs() < 1e-6 && (dy - line.1 / hypot).abs() < 1e-6, "{given}: {dx},{dy}");
    }
}

#[test]
fn filters_run_in_the_order_they_are_written() {
    use crate::paint::{ColorFilter, FilterOp};
    let style = style_of(
        r#"<div style="color:#102030;filter:drop-shadow(1px 2px 3px red) brightness(1.5) blur(3px) drop-shadow(4px 5px) blur(4px)"></div>"#,
    );
    let fx = style.effects.as_deref().expect("effects");
    let kinds: Vec<_> = fx.filter.iter().map(|op| match op {
        FilterOp::Blur(sigma) => format!("blur {sigma}"),
        FilterOp::DropShadow(shadow) => format!("shadow {} {} {}", shadow.x, shadow.y, shadow.blur),
        FilterOp::Color(ColorFilter::Brightness(by)) => format!("brightness {by}"),
        FilterOp::Color(other) => format!("{other:?}"),
    }).collect();
    assert_eq!(kinds, ["shadow 1 2 3", "brightness 1.5", "blur 3", "shadow 4 5 0", "blur 4"]);
    // Blurs one after another add up as their variances do.
    assert_eq!((style.filter_blur(), style.brightness(), style.drop_shadows().len()), (5.0, 1.5, 2));
    assert_eq!(style.drop_shadows()[1].x, 4.0);

    // A second color step leaves no single brightness to speak of.
    let both = style_of(r#"<div style="filter:brightness(2) invert()"></div>"#);
    assert_eq!((both.brightness(), both.effects.as_deref().map(|fx| fx.color_filters().count())), (1.0, Some(2)));
    let none = style_of(r#"<div style="filter:none"></div>"#);
    assert_eq!((none.filter_blur(), none.brightness(), none.drop_shadows().len()), (0.0, 1.0, 0));
    for (good, bad) in [("blur(2px) invert(1)", "blur(2px) shine(1)"), ("drop-shadow(0 1px 2px red)", "drop-shadow(red)"), ("none", "blur(-1px)")] {
        assert!(crate::cascade::supports_declaration("filter", good), "{good}");
        assert!(!crate::cascade::supports_declaration("filter", bad), "{bad}");
    }
}

/// The box a background ends at that isn't clipped to the letters.
fn ends_at(clip: crate::paint::BackgroundClip) -> crate::paint::BoxArea {
    match clip {
        crate::paint::BackgroundClip::Box(area) => area,
        crate::paint::BackgroundClip::Text => panic!("clipped to the letters"),
    }
}

#[test]
fn each_background_layer_has_its_own_clip_and_text_is_one() {
    use crate::paint::{BackgroundClip::{Box, Text}, BoxArea::{Border, Content, Padding}};
    let white = crate::color::Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    let image = "linear-gradient(red, blue)";
    for (css, images, color) in [
        (format!("background:{image} text, white padding-box"), vec![Text], Box(Padding)),
        (format!("background:{image} content-box, white text"), vec![Box(Content)], Text),
        (format!("background:{image} padding-box text, none, white"), vec![Text], Box(Border)),
        (format!("background:{image}, {image} text, {image} padding-box, white"), vec![Box(Border), Text, Box(Padding)], Box(Border)),
        (format!("background:{image} text, white;-webkit-background-clip:content-box, text"), vec![Box(Content)], Text),
        (format!("background-image:{image}, {image}, {image};background-color:white;background-clip:text, padding-box"), vec![Text, Box(Padding), Text], Text),
        // Only as many clips count as there are layers.
        (format!("background-image:{image};background-color:white;background-clip:border-box, text"), vec![Box(Border)], Box(Border)),
    ] {
        for style in [style_over(&css, ""), style_over("", &css)] {
            let fx = style.effects.as_deref().expect("effects");
            assert_eq!(((0..fx.background_images.len()).map(|k| fx.image_clip(k)).collect::<Vec<_>>(), style.color_clip()), (images.clone(), color), "{css}");
            assert_eq!(style.clips_to_text(), images.contains(&Text) || color == Text, "{css}");
            // A color for the letters alone draws no box behind them.
            assert_eq!((style.background_color, style.box_color()), (white, (color != Text).then_some(white)), "{css}");
        }
    }
    // The letters it was clear for still show with a color of the box below them.
    let clear = style_over("", &format!("color:#123456;-webkit-text-fill-color:transparent;background:{image} text, white"));
    assert!(!clear.color.is_visible());
    let covered = style_over("", &format!("color:#123456;-webkit-text-fill-color:transparent;background:{image}, white;background-clip:border-box, border-box, text"));
    assert!(covered.color.is_visible(), "no layer of it fills the letters");
    for (value, valid) in [("text, padding-box", true), ("text", true), ("text, sideways", false), ("text padding-box", false)] {
        assert_eq!(crate::cascade::supports_declaration("background-clip", value), valid, "{value}");
    }
    assert_eq!(style_over("", &format!("background-image:{image};background-clip:text, sideways")).color_clip(), Box(Border), "a value CSS can't read clips nothing");
}

#[test]
fn pictures_and_backgrounds_know_the_box_they_are_placed_in() {
    use crate::paint::BoxArea::{Border, Content, Padding};
    let position = |css: &str| style_of(&format!(r#"<div style="{css}"></div>"#)).object_position.clone();
    let (px, pct) = (Length::px, Length::pct);
    for (css, want) in [
        ("", [pct(50.0), pct(50.0)]), ("object-position:left", [pct(0.0), pct(50.0)]), ("object-position:bottom", [pct(50.0), pct(100.0)]),
        ("object-position:25% 10px", [pct(25.0), px(10.0)]), ("object-position:top right", [pct(100.0), pct(0.0)]),
        ("object-position:right 4px bottom 25%", [Length::Calc { px: -4.0, pct: 100.0 }, pct(75.0)]), ("object-position:10px sideways", [pct(50.0), pct(50.0)]),
    ] {
        assert_eq!(position(css), want, "{css}");
    }
    assert!(crate::cascade::supports_declaration("object-position", "right 4px top 2px"));
    assert!(!crate::cascade::supports_declaration("object-position", "middle"));

    let boxes = |css: &str| {
        let style = style_of(&format!(r#"<div style="{css}"></div>"#));
        let fx = style.effects.clone().unwrap_or_default();
        ([fx.background_origin_for(0), fx.background_origin_for(1)], [fx.background_clip_for(0), fx.background_clip_for(1)].map(ends_at), ends_at(fx.color_clip()))
    };
    let two = "background-image:linear-gradient(red,red),linear-gradient(blue,blue)";
    assert_eq!(boxes(two), ([Padding; 2], [Border; 2], Border));
    assert_eq!(boxes(&format!("{two};background-origin:content-box;background-clip:padding-box,content-box")), ([Content; 2], [Padding, Content], Content));
    // One box in the shorthand is both; two are where the layer starts and where it ends.
    assert_eq!(boxes("background:linear-gradient(red,red) content-box").0[0], Content);
    let (origin, clip, _) = boxes("background:linear-gradient(red,red) border-box padding-box, linear-gradient(blue,blue)");
    assert_eq!((origin, clip), ([Border, Padding], [Padding, Border]));

    // Nothing here is inherited by itself, only when told to.
    let base = Document::empty("d", "D", 0.0);
    let html = r#"<div style="object-fit:cover;object-position:1px 2px;filter:blur(3px);background-origin:content-box">
        <p style="object-fit:inherit;object-position:inherit;filter:inherit;background-origin:inherit"></p><p></p></div>"#;
    let import = base.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let d = base.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let kids = d.index().children(&d.roots[0]).to_vec();
    let [told, plain] = [0, 1].map(|i| tree.nodes[tree.by_id[&kids[i]]].style.clone());
    assert_eq!((told.object_fit, told.object_position.clone(), told.filter_blur()), (crate::style::ObjectFit::Cover, [px(1.0), px(2.0)], 3.0));
    assert_eq!(told.effects.as_deref().map(|fx| fx.background_origin_for(0)), Some(Content));
    assert_eq!((plain.object_position.clone(), plain.effects.is_none()), ([pct(50.0), pct(50.0)], true));
}

/// The style of an element with a class whose rule sets `rule`, and `inline` over it.
fn style_over(rule: &str, inline: &str) -> std::sync::Arc<ComputedStyle> {
    let base = Document::empty("d", "D", 0.0);
    let html = format!("<style>.a{{{rule}}}</style><p class='a' style='{inline}'></p>");
    let import = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).unwrap();
    let d = base.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    tree.nodes[tree.by_id[&d.roots[0]]].style.clone()
}

#[test]
fn a_background_shorthand_resets_the_boxes_and_size_set_before_it() {
    use crate::paint::BoxArea::{Border, Content, Padding};
    let boxes = "background-origin:content-box;background-clip:content-box;background-size:10px 10px";
    for given in ["red", "none", "transparent", "NONE", "linear-gradient(red,blue)", "linear-gradient(red,blue), red"] {
        let reset = style_over(boxes, &format!("background:{given}"));
        let fx = reset.effects.as_deref().cloned().unwrap_or_default();
        assert_eq!((fx.background_origin_for(0), ends_at(fx.background_clip_for(0)), ends_at(fx.color_clip())), (Padding, Border, Border), "{given}");
        assert!(fx.background_size_for(0).is_none_or(|size| *size == crate::paint::TileSize::AUTO), "{given}");
        // What the shorthand names itself still counts.
        let named = style_over(boxes, &format!("background:linear-gradient(red,blue) border-box padding-box, {given}"));
        let fx = named.effects.as_deref().expect("effects");
        assert_eq!((fx.background_origin_for(0), ends_at(fx.background_clip_for(0))), (Border, Padding), "{given}");
        // Declared over the shorthand, they win.
        let over = style_over(&format!("background:{given}"), boxes);
        assert_eq!(ends_at(over.color_clip()), Content, "{given}");
    }
    assert!(style_over("", "background:red").effects.is_none(), "a plain color adds no effects");
}

#[test]
fn prefixed_longhands_and_their_shorthand_reset_each_other() {
    let fill = "background:linear-gradient(red,blue)";
    // Whatever the names a block is sorted by, its longhand counts over its shorthand.
    assert!(style_over("", &format!("{fill};-webkit-background-clip:text")).clips_to_text());
    assert!(style_over(&format!("{fill};-webkit-background-clip:text"), "").clips_to_text());
    assert!(style_over(fill, "-webkit-background-clip:text").clips_to_text());
    assert!(!style_over("-webkit-background-clip:text", fill).clips_to_text());
    let mask = style_over("", "-webkit-mask:linear-gradient(red,blue);-webkit-mask-size:10px 10px");
    assert_eq!(mask.effects.as_deref().map(|fx| fx.mask_size.clone()), Some(vec![tile_size("10px 10px")]));
    for given in ["none", "linear-gradient(red,blue)"] {
        let names: Vec<_> = crate::shorthand::expand("-webkit-mask", given).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["mask-image", "mask-position", "mask-repeat", "mask-size"], "{given}");
    }
}

#[test]
fn a_background_color_is_clipped_like_the_lowest_declared_layer() {
    use crate::paint::BoxArea::{Border, Content, Padding};
    let clip = |css: &str| style_of(&format!(r#"<div style="background-color:red;{css}"></div>"#)).effects.as_deref().map(|fx| ends_at(fx.color_clip()));
    let image = "linear-gradient(red,blue)";
    for (images, clips, want) in [
        // Only as many clips count as there are layers, painted or not.
        ("none".to_owned(), "border-box, content-box", Border),
        (image.to_owned(), "padding-box, content-box", Padding),
        (format!("{image}, none"), "border-box, content-box", Content),
        // Too few start over.
        (format!("{image}, none, none"), "content-box, padding-box", Content),
        ("none, none, none".to_owned(), "border-box, content-box", Border),
        ("none, none".to_owned(), "border-box, content-box", Content),
    ] {
        assert_eq!(clip(&format!("background-image:{images};background-clip:{clips}")), Some(want), "{images} / {clips}");
        assert_eq!(clip(&format!("background-clip:{clips};background-image:{images}")), Some(want), "{clips} / {images}");
    }
    // Without an image there is one layer.
    assert_eq!(clip("background-clip:padding-box, content-box"), Some(Padding));
    assert_eq!(clip(&format!("background-image:{image}, {image};background-image:none;background-clip:padding-box, content-box")), Some(Padding));
}

#[test]
fn a_background_told_to_inherit_takes_its_boxes_too() {
    use crate::paint::BoxArea::{Border, Content, Padding};
    let child = |outer: &str, inner: &str| {
        let base = Document::empty("d", "D", 0.0);
        let html = format!("<div style='{outer}'><p style='{inner}'></p></div>");
        let import = base.import_html(&html, sheet_model::html::Target::Append { parent: None }).unwrap();
        let d = base.apply(&sheet_model::Transaction::new("T", import.operations)).unwrap().document;
        let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
        tree.nodes[tree.by_id[&d.index().children(&d.roots[0])[0]]].style.clone()
    };
    let layers = "background:linear-gradient(red,red) 1px 2px/3px 4px border-box padding-box, content-box blue";
    let told = child(layers, "background:inherit");
    let fx = told.effects.as_deref().expect("effects");
    assert_eq!((fx.background_origin_for(0), ends_at(fx.background_clip_for(0))), (Border, Padding));
    // The color ends at the lowest layer's box, though that layer has no picture.
    assert_eq!((fx.background_images.len(), fx.background_layer_count, ends_at(fx.color_clip())), (1, 2, Content));
    assert_eq!((fx.background_size[0].clone(), fx.background_position[0].clone()), (tile_size("3px 4px"), [Length::px(1.0), Length::px(2.0)]));
    assert!(child(layers, "").background_images().is_empty());

    // `text` is a box of the shorthand like any other, and the next shorthand takes it back.
    let text = "background:linear-gradient(red,blue) text";
    assert!(style_over(text, "").clips_to_text() && child(text, "background:inherit").clips_to_text());
    assert!(!child(text, "").clips_to_text());
    assert!(!style_over(text, "background:linear-gradient(red,blue)").clips_to_text());
    // A value CSS can't read takes nothing back.
    assert!(style_over(text, "background:linear-gradient(red,blue) sideways").clips_to_text());
}

#[test]
fn signed_zero_radii_override_earlier_corners_while_negative_radii_do_not() {
    use crate::cascade::supports_declaration;
    for ok in ["-0", "-0px", "-0%", "-0.0rem", "0px -0px", "calc(-10px)"] {
        assert!(supports_declaration("border-top-left-radius", ok), "should accept {ok}");
    }
    for bad in ["-3px", "-.5px", "-1%", "-1e-3px", "10px -2px"] {
        assert!(!supports_declaration("border-top-left-radius", bad), "should reject {bad}");
    }
    assert!(supports_declaration("border-top-width", "-0px"));
    assert!(!supports_declaration("border-top-width", "-1px"));

    assert_eq!(style_over("border-top-left-radius:20px", "border-top-left-radius:-0px").radius[0], [Length::px(0.0), Length::px(0.0)]);
    assert_eq!(style_over("border-top-left-radius:20px", "border-top-left-radius:-0%").radius[0], [Length::pct(0.0), Length::pct(0.0)]);
    assert_eq!(style_over("border-top-left-radius:20px", "border-top-left-radius:-3px").radius[0], [Length::px(20.0), Length::px(20.0)]);
}

#[test]
fn position_grammar_rejects_same_axis_and_misordered_keywords() {
    use crate::cascade::supports_declaration;
    for ok in [
        "left", "top", "center", "25%",
        "left top", "top left", "center left", "top center", "left 20%", "20% top", "center 20%", "20% 30%",
        "left 10px top", "top 10px left", "top left 10px", "center bottom 4px", "left 10px center",
        "right 4px bottom 25%", "bottom 25% right 4px",
    ] {
        assert!(supports_declaration("object-position", ok), "should accept {ok}");
    }
    for bad in ["left right", "right left", "top bottom", "10px left", "top 10px", "center 10px bottom", "left 10px right 10px"] {
        assert!(!supports_declaration("object-position", bad), "should reject {bad}");
    }
    // Invalid `object-position` leaves both initial and earlier valid declarations intact.
    assert_eq!(style_of(r#"<img style="object-position:left right">"#).object_position, [Length::pct(50.0), Length::pct(50.0)]);
    assert_eq!(style_over("object-position:right", "object-position:left right").object_position, [Length::pct(100.0), Length::pct(50.0)]);
    assert_eq!(style_of(r#"<img style="object-position:right 4px bottom 25%">"#).object_position, [
        Length::Calc { px: -4.0, pct: 100.0 },
        Length::Calc { px: 0.0, pct: 75.0 },
    ]);
}

#[test]
fn math_functions_fold_fixed_lengths_and_keep_percentages_for_layout() {
    let width = |value: &str| style_of(&format!(r#"<div style="width:{value};font-size:20px"></div>"#)).width;
    for (value, px) in [
        ("clamp(100px, 50px, 200px)", 100.0),
        ("clamp(100px, 300px, 200px)", 200.0),
        ("clamp(100px, 150px, 200px)", 150.0),
        // The lower bound wins over a smaller upper one.
        ("clamp(300px, 50px, 200px)", 300.0),
        // The 800px viewport makes 2vw 16px.
        ("clamp(1em, 2vw + 1em, 30px)", 30.0),
        ("clamp(1em, 2vw + 1em, 3em)", 36.0),
        ("min(300px, 10em, 40vw)", 200.0),
        ("max(10px, 1em)", 20.0),
        ("calc(min(80px, 100px) / 2 + 5px)", 45.0),
        ("max(min(10px, 20px), 15px)", 15.0),
        ("max(-10px, -4px)", -4.0),
    ] {
        assert_eq!(width(value).fixed(), Some(px), "{value}");
    }
    for (value, basis, px) in [
        ("clamp(120px, 10%, 300px)", 400.0, 120.0),
        ("clamp(120px, 50%, 300px)", 400.0, 200.0),
        ("clamp(120px, 50%, 300px)", 800.0, 300.0),
        ("min(100% - 32px, 1200px)", 390.0, 358.0),
        ("min(100% - 32px, 1200px)", 1600.0, 1200.0),
        ("max(50%, 300px)", 400.0, 300.0),
        ("max(50%, 300px)", 800.0, 400.0),
        ("min(100% - 40px, 60%, 500px)", 80.0, 40.0),
        ("min(100% - 40px, 60%, 500px)", 200.0, 120.0),
        ("min(100% - 40px, 60%, 500px)", 1000.0, 500.0),
        ("calc(100% - min(25%, 60px) * 2)", 100.0, 50.0),
        ("calc(100% - min(25%, 60px) * 2)", 1000.0, 880.0),
        ("calc(max(10%, 30px) / 2)", 1000.0, 50.0),
    ] {
        let length = width(value);
        assert_eq!(length.fixed(), None, "{value} depends on its reference box");
        let got = length.resolve(basis).expect(value);
        assert!((got - px).abs() < 0.001, "{value} of {basis}: {got}, not {px}");
        // What the inspector shows is CSS for the same length.
        let shown = width(&length.to_string()).resolve(basis);
        assert!(shown.is_some_and(|shown| (shown - px).abs() < 0.001), "{value} shows as {length}, which is {shown:?} of {basis}");
    }
    // One invalid argument makes the declaration invalid, as in a browser.
    for value in ["min(50%, auto)", "min()", "min(10px,)", "clamp(1px, 2px)", "max(10px, 3furlong)"] {
        assert!(width(value).is_auto(), "{value}");
        assert!(!crate::cascade::supports_declaration("width", value), "{value}");
    }
    assert!(crate::cascade::supports_declaration("width", "min(50%, 300px)"));
}

#[test]
fn math_functions_compare_numbers_as_numbers() {
    let width = |value: &str| style_of(&format!(r#"<div style="width:{value}"></div>"#)).width;
    for (value, basis, px) in [
        ("calc(100% / max(2, 3))", 600.0, 200.0),
        ("calc(min(2, 3) * 10px)", 0.0, 20.0),
        ("calc(10px * clamp(1, 5, 3))", 0.0, 30.0),
        ("calc(100% / (min(1, 2) + max(1, 1.5) * 2))", 400.0, 100.0),
        ("max(10px * min(4, 5), 5%)", 400.0, 40.0),
    ] {
        let got = width(value).resolve(basis);
        assert!(got.is_some_and(|got| (got - px).abs() < 0.01), "{value} of {basis}: {got:?}");
    }
    // Numbers and lengths don't compare, a length can't divide, and a number is not a width.
    for value in ["max(2, 10px)", "clamp(1px, 2, 3px)", "min(2, 3)", "calc(10px / max(1px, 2px))", "calc(10px / min(0, 1))"] {
        assert!(width(value).is_auto(), "{value}");
    }
}

#[test]
fn a_fluid_font_size_scales_with_the_viewport_between_its_bounds() {
    let base = Document::empty("d", "D", 0.0);
    let html = r#"<h1 style="font-size:clamp(2rem, 1rem + 3vw, 4rem);line-height:max(1em, 40px)">Title</h1>"#;
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let d = base.apply(&sheet_model::Transaction::new("T", plan.operations)).expect("apply").document;
    for (viewport, size, line) in [(1000.0, 46.0, 46.0), (400.0, 32.0, 40.0), (3000.0, 64.0, 64.0)] {
        let tree = StyledTree::build(&d, &d.roots, Env { viewport: (viewport, 600.0) });
        let style = &tree.nodes[tree.by_id[&d.roots[0]]].style;
        assert_eq!((style.font_size, style.line_height), (size, crate::style::LineHeight::Px(line)), "{viewport}");
    }
}

#[test]
fn only_a_negative_literal_is_an_invalid_radius_and_math_below_zero_is_not() {
    use crate::length::negative_literal;
    for negative in ["-3px", " -0.5%", "-1e2px", "-2"] {
        assert!(negative_literal(negative), "{negative}");
    }
    for other in ["3px", "-0px", "-0%", "calc(-3px)", "min(-3px, 50%)", "-moz-calc(1px)", "auto", ""] {
        assert!(!negative_literal(other), "{other}");
    }
    let radius = |value: &str| style_over("border-top-left-radius:20px", &format!("border-top-left-radius:{value}")).radius[0][0].clone();
    assert_eq!(radius("-3px"), Length::px(20.0), "keeps the one before it");
    assert_eq!(radius("calc(-3px)"), Length::px(-3.0), "counts, and is drawn as 0");
    assert_eq!(radius("min(50%, 8px)").resolve(10.0), Some(5.0));
}

#[test]
fn gradient_stops_and_halfway_points_take_math() {
    use crate::paint::{Image, parse_image};
    let image = "linear-gradient(90deg, red min(20%, 30px), max(30%, 50px), blue clamp(60px, 80%, 500px), lime calc(100% - 10px))";
    let Some(Image::Linear { stops, .. }) = parse_image(image, &UNITS) else { panic!("linear") };
    assert_eq!(stops.list.len(), 3, "the lone length is a halfway point");
    let at = |line: f32| {
        let [a, b, c] = &stops.list[..] else { panic!("three stops") };
        [&a.at, &a.hint, &b.at, &c.at].map(|at| at.as_ref().expect("a position").resolve(line))
    };
    let near = |got: [f32; 4], want: [f32; 4]| assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-5), "{got:?}, not {want:?}");
    near(at(100.0), [0.2, 0.5, 0.8, 0.9]);
    near(at(1000.0), [0.03, 0.3, 0.5, 0.99]);
    assert!(at(0.0).iter().all(|at| at.is_finite()), "a box with no room still has a gradient");

    let Some(Image::Radial { stops, .. }) = parse_image("radial-gradient(red, blue min(50%, 40px))", &UNITS) else { panic!("radial") };
    assert_eq!(stops.list[1].at.as_ref().map(|at| at.resolve(200.0)), Some(0.2));
    let Some(Image::Conic { stops, .. }) = parse_image("conic-gradient(red 25%, blue 180deg)", &UNITS) else { panic!("conic") };
    assert_eq!(stops.list.iter().map(|s| s.at.as_ref().map(|at| at.resolve(0.0))).collect::<Vec<_>>(), [Some(0.25), Some(0.5)]);
}

#[test]
fn text_indent_takes_math_and_inherits_it() {
    let base = Document::empty("d", "D", 0.0);
    let html = r#"<div style="text-indent:min(10%, 30px)"><p>a</p><p style="text-indent:initial">b</p><p style="text-indent:auto">c</p></div>"#;
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let d = base.apply(&sheet_model::Transaction::new("T", plan.operations)).expect("apply").document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let kids = d.index().children(&d.roots[0]).to_vec();
    let text = |id: &str| tree.nodes[tree.by_id[id]].style.text.clone();
    for id in [&d.roots[0], &kids[0], &kids[2]] {
        let text = text(id).expect("details");
        assert!(text.shapes(), "the shaper hears of it");
        assert_eq!([200.0, 1000.0].map(|width| text.indent_in(width)), [20.0, 30.0]);
    }
    assert_eq!(text(&kids[1]), None);
}

#[test]
fn shorthands_and_positions_take_math_like_their_longhands() {
    let fx = |css: &str| style_of(&format!(r#"<div style="{css}"></div>"#));
    let border = fx("font-size:20px;border:max(1px, 0.2em) solid #000").border.top;
    assert_eq!(border.used_width(), 4.0);
    for (font, size, line) in [
        ("italic 700 clamp(10px, 2vw, 30px)/1.5 Inter", 16.0, crate::style::LineHeight::Factor(1.5)),
        ("400 calc(20px / 2 + 8px)/max(10px, 24px) Inter", 18.0, crate::style::LineHeight::Px(24.0)),
        ("max(12px, 1vw) / 2 Inter", 12.0, crate::style::LineHeight::Factor(2.0)),
        ("12px Inter", 12.0, crate::style::LineHeight::Normal),
    ] {
        let s = fx(&format!("font:{font}"));
        assert_eq!((s.font_size, s.line_height), (size, line), "{font}");
        assert!(s.font_family.contains("Inter"), "{font}");
    }
    let line = fx("text-decoration:underline max(2px, 0.05em) red").text.as_deref().map(|t| t.line.thickness);
    assert_eq!(line, Some(Some(2.0)));

    let layered = fx("background:linear-gradient(red, blue) right min(10%, 20px) top 0 / min(100%, 40px) 20px no-repeat");
    let effects = layered.effects.as_deref().expect("effects");
    assert_eq!(effects.background_size, [tile_size("min(100%, 40px) 20px")]);
    let object = fx("object-position:right min(10%, 20px) bottom max(10%, 20px)").object_position.clone();
    // Of the room left over: as far from the far edge as it says.
    assert_eq!(object.each_ref().map(|at| at.resolve(100.0)), [Some(90.0), Some(80.0)]);
    assert_eq!(object.each_ref().map(|at| at.resolve(1000.0)), [Some(980.0), Some(900.0)]);
}

#[test]
fn gradients_count_ems_and_the_viewport_of_the_element_they_are_on() {
    use crate::paint::{Image, Reach};
    let style = style_of(r#"<div style="font-size:24px;background-image:linear-gradient(90deg, red clamp(10px, 50%, 2em), max(5vw, 1%), blue min(90%, 5vh)),radial-gradient(2em max(10%, 1vw), red, blue 1em);mask-image:linear-gradient(red 1.5em, blue min(100%, 10vw))"></div>"#);
    let at = |stop: &crate::paint::StopAt, line: f32| (stop.resolve(line) * line * 100.0).round() / 100.0;
    let [Image::Linear { stops, .. }, Image::Radial { reach, stops: rings, .. }] = style.background_images() else { panic!("{:?}", style.background_images()) };
    let [red, blue] = &stops.list[..] else { panic!("{stops:?}") };
    let place = |at: &Option<crate::paint::StopAt>| at.clone().expect("a position");
    // Half of an 80px line is 40px, which 2em of 24px text leaves room for.
    assert_eq!([at(&place(&red.at), 80.0), at(&place(&red.at), 200.0)], [40.0, 48.0]);
    assert_eq!([at(&place(&red.hint), 80.0), at(&place(&blue.at), 80.0)], [40.0, 30.0]);
    assert_eq!(at(&place(&rings.list[1].at), 80.0), 24.0);
    let Reach::Radii(across, down) = reach else { panic!("{reach:?}") };
    assert_eq!([across.resolve(100.0), down.resolve(20.0), down.resolve(200.0)], [Some(48.0), Some(8.0), Some(20.0)]);
    let mask = &style.effects.as_deref().expect("effects").mask_images[..];
    let [Image::Linear { stops, .. }] = mask else { panic!("{mask:?}") };
    assert_eq!([at(&place(&stops.list[0].at), 100.0), at(&place(&stops.list[1].at), 100.0)], [36.0, 80.0]);
}

#[test]
fn a_tile_is_as_big_as_its_element_and_window_say() {
    use crate::paint::TileSize;
    let sizes = |css: &str| style_of(&format!(r#"<div style="font-size:24px;background-image:linear-gradient(red, blue);mask-image:linear-gradient(red, blue);{css}"></div>"#)).effects.as_deref().map(|fx| (fx.background_size.clone(), fx.mask_size.clone())).expect("effects");
    let sides = |x: f32, y: f32| TileSize::Sides([Some(Length::px(x)), Some(Length::px(y))]);
    assert_eq!(sizes("background-size:2em 10vw;mask-size:1.5em 10vh").0, [sides(48.0, 80.0)]);
    assert_eq!(sizes("background-size:2em 10vw;mask-size:1.5em 10vh").1, [sides(36.0, 60.0)]);
    assert_eq!(sizes("background-size:Cover, CONTAIN, Auto 1em").0, [TileSize::Cover, TileSize::Contain, TileSize::Sides([None, Some(Length::px(24.0))])]);
    assert_eq!(sizes("background-size:calc(-1em) min(-3px, 5vw)").0, [sides(-24.0, -3.0)], "counts, and is drawn as 0");
    // A list with a layer CSS can't read counts for nothing, so the one before it holds.
    for bad in ["-1px", "1px -2%", "10px, -10px", "cover 10px", "1px 2px 3px", "min-content", "5"] {
        for name in ["background-size", "mask-size"] {
            assert!(!crate::cascade::supports_declaration(name, bad), "{name}: {bad}");
            let given = style_over(&format!("{name}:7px"), &format!("{name}:{bad}"));
            let fx = given.effects.as_deref().expect("effects");
            assert_eq!(if name == "mask-size" { &fx.mask_size } else { &fx.background_size }, &[tile_size("7px")], "{name}: {bad}");
        }
    }
    assert!(["cover", "auto 20px", "min(30px, 50% - 60px) 1em, contain", "calc(-1px)"].iter().all(|good| crate::cascade::supports_declaration("background-size", good)));
}

#[test]
fn malformed_and_overly_nested_math_expressions_are_rejected() {
    for bad in [
        "min(10px +)",
        "max(10px -)",
        "clamp(1px, 2px +, 3px)",
        "calc(10px +)",
        "min(10px + 2)",
        "max(2 + 10px)",
        "calc(10px + 2)",
        "clamp(1px, 10px + 2, 20px)",
    ] {
        assert!(!crate::cascade::supports_declaration("border-top-left-radius", bad), "{bad} must be rejected");
        let s = style_over("border-top-left-radius:50px", &format!("border-top-left-radius:{bad}"));
        assert_eq!(s.radius[0][0].fixed(), Some(50.0), "{bad} must not overwrite earlier radius");
    }
    // Complete sums and numeric-only comparisons used as factors stay valid.
    assert!(crate::cascade::supports_declaration("border-top-left-radius", "min(10px + 2px, 20px)"));
    assert!(crate::cascade::supports_declaration("width", "calc(10px * min(1 + 2, 4))"));
    // Nesting depth counts each syntactic function once up to MAX_MATH_DEPTH (32) and rejects beyond.
    let nested_ok = format!("{}10px{}", "min(".repeat(32), ")".repeat(32));
    assert_eq!(style_of(&format!("<div style='width:{nested_ok}'></div>")).width.fixed(), Some(10.0));
    let nested_too_deep = format!("{}10px{}", "min(".repeat(33), ")".repeat(33));
    assert!(!crate::cascade::supports_declaration("width", &nested_too_deep));
    let deep = format!("{}10px{}", "calc(".repeat(33), ")".repeat(33));
    assert!(!crate::cascade::supports_declaration("width", &deep));
    // Wide sums and chained scales stay flat without overflowing intermediate scale products.
    let wide = format!("calc({})", vec!["min(1px, 1%)"; 500].join(" + "));
    assert_eq!(style_of(&format!("<div style='width:{wide}'></div>")).width.resolve(200.0), Some(500.0));
    let scaled = format!("calc(min(1px, 1%){})", " * 1".repeat(500));
    assert_eq!(style_of(&format!("<div style='width:{scaled}'></div>")).width.resolve(200.0), Some(1.0));
    let extreme = style_of("<div style='width:calc(min(0.00000000000000000001px, 1%) * 1e20 * 1e20 / 1e20)'></div>");
    let resolved = extreme.width.resolve(100.0).expect("finite resolved length");
    assert!((resolved - 1.0).abs() < 1e-5, "expected ~1px, got {resolved}");
}

#[test]
fn structural_selectors_are_static_and_nested_input_states_reach_play() {
    let uses_input = |s| crate::selector::parse_element_list(s).expect("selectors")
        .iter().any(crate::selector::Selector::uses_input);
    for s in [":root", "article:nth-child(even)", "[title=':hover']", ":not(:empty)", ".row\\:active"] {
        assert!(!uses_input(s), "{s}");
    }
    for s in ["a:hover", "main:active .text", ":where(:focus-within, .box)", "button:not(:is(:focus-visible))",
        ":nth-child(2 of :hover, :focus)", "a, input:checked"] {
        assert!(uses_input(s), "{s}");
    }
}

#[test]
fn sparse_inspection_keeps_the_scope_ancestors_siblings_and_empty_state() {
    use std::collections::HashSet;
    let doc = Document::empty("d", "Wide", 0.);
    for sibling in [false, true] {
        let css = if sibling { "i + section:last-child {width:27px}" } else { "section {width:27px}" };
        let html = format!("<style>:root{{--accent:#354151}}main{{color:var(--accent)}}{css}section:empty{{width:1px}}</style>\
            <main>{}<section><b></b></section></main>", "<i></i>".repeat(100));
        let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("html");
        let doc = doc.apply(&sheet_model::Transaction::new("Wide", plan.operations)).expect("apply").document;
        let target = doc.index().children(&plan.roots[0]).last().expect("last child").clone();
        let inspect = |ids| StyledTree::inspect(&doc, &None, Env { viewport: (1000., 800.) }, &ids, &Default::default(), Default::default());
        let sparse = inspect(HashSet::from([target.clone()]));
        let full = inspect(doc.nodes.keys().cloned().collect());
        assert_eq!(sparse[&target].declared["width"], "27px");
        assert_eq!(sparse[&target].effective["color"], "#354151");
        assert_eq!(sparse[&target].declared, full[&target].declared);
        assert_eq!(sparse[&target].effective, full[&target].effective);
        assert_eq!(sparse[&target].sources["color"].variables, full[&target].sources["color"].variables);
    }
}

#[test]
fn form_control_properties_reset_and_answer_supports() {
    use crate::cascade::supports_declaration;
    assert!(supports_declaration("accent-color", "red") && supports_declaration("accent-color", "auto"));
    assert!(supports_declaration("appearance", "none") && supports_declaration("-webkit-appearance", "none"));
    assert!(!supports_declaration("appearance", "wobble") && !supports_declaration("accent-color", "wobble"));
    let doc = sheet_model::Document::empty("d", "D", 0.);
    let html = "<input type='checkbox' style='appearance:none;-webkit-appearance:initial'>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("html");
    let doc = doc.apply(&sheet_model::Transaction::new("Box", plan.operations)).expect("apply").document;
    let styled = crate::StyledTree::build(&doc, &doc.roots, crate::Env { viewport: (400., 400.) });
    assert!(!styled.nodes[styled.by_id[&doc.roots[0]]].style.appearance_none);
}

#[test]
fn part_of_a_page_keeps_what_the_whole_page_decides() {
    use crate::cascade::Sheets;
    let mut doc = sheet_model::Document::empty("d", "D", 0.);
    let html = "<style>.page:empty{opacity:.5}.child:is(.a + .b .child){color:red}</style>
        <main class='page'><section class='a'></section><section class='b'><p class='child'>x</p></section></main>";
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("html");
    doc = doc.apply(&sheet_model::Transaction::new("Page", plan.operations)).expect("apply").document;
    let frames = doc.index().children(&doc.roots[0]).to_vec();
    let sheets = Sheets::compile_cached(&doc, (400., 400.));
    assert!(sheets.reads_siblings_of(doc.element(&frames[1]).expect("b")), "through a nested list");
    doc.metadata.layer_states.insert(frames[0].clone(), sheet_model::LayerState { hidden: true, ..Default::default() });
    let part = crate::StyledTree::build_part(&doc, &doc.roots, Some(&frames[..1]), crate::Env { viewport: (400., 400.) }, &sheets, &Default::default());
    assert_eq!(part.nodes[1].style.opacity, 1., "another part holds the page's visible frame");
}

#[test]
fn input_inside_a_list_reaches_the_page_only_when_the_page_could_match() {
    let doc = sheet_model::Document::empty("d", "D", 0.);
    let plan = doc.import_html("<main class='page'></main>", sheet_model::html::Target::Append { parent: None }).expect("html");
    let doc = doc.apply(&sheet_model::Transaction::new("Page", plan.operations)).expect("apply").document;
    let page = doc.element(&doc.roots[0]);
    for (selector, reaches) in [
        (".button:hover", false), (".button:is(:hover)", false), (".button:not(:is(:hover))", false),
        (".page:is(:hover) p", true), (":is(:hover) p", true), (".button:is(:hover p)", true), (".button:is(.page:hover p)", true),
        (".button:is(.card:hover p)", false),
    ] {
        let list = crate::selector::parse_list(selector).expect(selector);
        assert_eq!(list[0].input_reaches_page(page), reaches, "{selector}");
    }
}

#[test]
fn nth_of_type_selectors_match_by_type_position() {
    let html = r#"<style>
        .grid > :nth-of-type(2) { color: #112233; }
        .grid > :nth-last-of-type(2) { margin-right: 7px; }
        .grid > :only-of-type { padding-left: 9px; }
        .grid > p:nth-of-type(3 n) { padding-top: 13px; }
        .grid > p:nth-last-of-type(3 n) { padding-bottom: 13px; }
        .grid > p:nth-of-type(2n + 1) { padding-right: 5px; }
    </style>
    <div class="grid"><p>a</p><span>b</span><p>c</p><span>d</span><i>e</i></div>"#;
    let base = Document::empty("d", "NthOfType", 0.0);
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("plan");
    let d = base.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
    let tree = StyledTree::build(&d, &d.roots, Env { viewport: (800.0, 600.0) });
    let style = |id: &str| &tree.nodes[tree.by_id[id]].style;
    let kids = d.index().children(&d.roots[0]).to_vec();
    assert_eq!(kids.len(), 5);
    // p a and span b are the first of their type from the end; p c is the second p; i e is the only i.
    assert_eq!(style(&kids[0]).margin.right, Length::px(7.0));
    assert_eq!(style(&kids[0]).padding.right, Length::px(5.0));
    assert_eq!(style(&kids[0]).padding.top, Length::px(0.0));
    assert_eq!(style(&kids[0]).padding.bottom, Length::px(0.0));
    assert_eq!(style(&kids[1]).margin.right, Length::px(7.0));
    assert_eq!(style(&kids[2]).color.to_hex(), "#112233");
    assert_eq!(style(&kids[2]).margin.right, Length::px(0.0));
    assert_eq!(style(&kids[2]).padding.top, Length::px(0.0));
    assert_eq!(style(&kids[2]).padding.bottom, Length::px(0.0));
    assert_eq!(style(&kids[3]).color.to_hex(), "#112233");
    assert_eq!(style(&kids[4]).padding.left, Length::px(9.0));
    for bad in ["p:nth-of-type(3 n)", "p:nth-last-of-type(3 n)", "p:nth-of-type(+ 2)", "p:nth-of-type(- n)", "p:nth-of-type(2n 1)", "p:nth-of-type(2n + +1)"] {
        assert!(crate::selector::parse_list(bad).is_none(), "{bad} should be rejected");
    }
    for ok in ["p:nth-of-type(3n + 1)", "p:nth-of-type(3n-1)", "p:nth-of-type(-n + 3)", "p:nth-of-type(odd)", "p:nth-of-type(even)"] {
        assert!(crate::selector::parse_list(ok).is_some(), "{ok} should be accepted");
    }
}

#[test]
fn editable_effects_keep_authored_filters_and_hidden_settings() {
    use crate::effects::{self, Kind, Layer};
    let mut list = Kind::ALL.map(Layer::new);
    list[1].hidden = true;
    list[1].x = -19.;
    let css = effects::css(&list);
    assert_eq!(effects::css(&effects::parse(&css).expect("round trip")), css);
    let s = style_of(&format!("<div style='box-shadow:1px 2px red;filter:brightness(.7);backdrop-filter:saturate(2);-sheet-effects:{css}'></div>"));
    let fx = s.effects.as_deref().expect("layers");
    assert_eq!(fx.layers.len(), 9);
    assert_eq!(fx.shadows.len(), 6);
    assert_eq!(fx.shadows[0].x, 1.);
    assert_eq!(fx.shadows.iter().filter(|s| s.inset).count(), 3);
    assert_eq!(fx.filter.len(), 2);
    assert_eq!(fx.backdrop_filter.len(), 2);
    for bad in ["noise(NaN% 2px)", "blur(-2px)", "bevel(20px)", "noise(30% 0px)", "unknown(1)"] {
        assert!(effects::parse(bad).is_none());
    }
    let upper = effects::parse("BLUR(12PX) drop-shadow(HIDDEN 1PX 2PX 3PX 0PX #000)").expect("case insensitive");
    assert_eq!(upper.len(), 2);
    assert_eq!(upper[0].blur, 12.);
    assert!(upper[1].hidden);

    let doc = Document::empty("d", "Inherit", 0.0);
    let plan = doc.import_html("<div style='-sheet-effects:blur(8px)'><div style='-sheet-effects:inherit'></div></div>", sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
    let tree = StyledTree::build(&doc, &doc.roots, Env { viewport: (800., 600.) });
    let index = doc.index();
    let child_id = &index.children(&doc.roots[0])[0];
    let cfx = tree.nodes[tree.by_id[child_id]].style.effects.as_deref().expect("inherited effects");
    assert_eq!(cfx.layers.len(), 1);
    assert_eq!(cfx.layers[0].blur, 8.);
    assert_eq!(cfx.filter.len(), 1);

    let doc2 = Document::empty("d", "InheritBoth", 0.0);
    let plan2 = doc2.import_html(
        "<div style='filter:brightness(.7);backdrop-filter:saturate(2);-sheet-effects:blur(8px) backdrop-blur(6px)'><div style='filter:inherit;backdrop-filter:inherit;-sheet-effects:inherit'></div></div>",
        sheet_model::html::Target::Append { parent: None },
    ).expect("import");
    let doc2 = doc2.apply(&sheet_model::Transaction::new("Insert", plan2.operations)).expect("apply").document;
    let tree2 = StyledTree::build(&doc2, &doc2.roots, Env { viewport: (800., 600.) });
    let index2 = doc2.index();
    let child2_id = &index2.children(&doc2.roots[0])[0];
    let cfx2 = tree2.nodes[tree2.by_id[child2_id]].style.effects.as_deref().expect("inherited both");
    assert_eq!(cfx2.layers.len(), 2);
    assert_eq!(cfx2.filter.len(), 2);
    assert_eq!(cfx2.backdrop_filter.len(), 2);
}

#[test]
fn grid_areas_and_placement_shorthands_parse_into_placement() {
    use crate::style::GridLine;
    let areas = style_of(r#"<div style='display:grid;grid-template-areas:"head side" "main side"'></div>"#);
    let grid = areas.grid.as_ref().expect("grid style");
    assert_eq!(grid.areas.len(), 2);
    assert_eq!(grid.areas[0], [Some("head".to_owned()), Some("side".to_owned())]);
    assert_eq!(grid.areas[1], [Some("main".to_owned()), Some("side".to_owned())]);
    assert_eq!(grid.area_bounds("side"), Some((0, 1, 2, 2)));

    let placed = style_of("<div style='display:grid;grid-column:2 / span 2;grid-row:1 / 3'></div>");
    let grid = placed.grid.as_ref().expect("grid style");
    assert_eq!(grid.column, (GridLine::Line(2), GridLine::Span(2)));
    assert_eq!(grid.row, (GridLine::Line(1), GridLine::Line(3)));

    let named = style_of("<div style='display:grid;grid-area:header'></div>");
    let grid = named.grid.as_ref().expect("grid style");
    assert_eq!(grid.area.as_deref(), Some("header"));

    let lines = style_of("<div style='display:grid;grid-area:1 / 2 / 3 / 4'></div>");
    let grid = lines.grid.as_ref().expect("grid style");
    assert_eq!(grid.row, (GridLine::Line(1), GridLine::Line(3)));
    assert_eq!(grid.column, (GridLine::Line(2), GridLine::Line(4)));
}

#[test]
fn grid_names_validate_and_areas_must_be_rectangles() {
    use crate::style::GridLine;
    for name in ["spanner", "spanish", "-main", "r\u{00e9}sum\u{00e9}"] {
        let style = style_of(&format!("<div style='display:grid;grid-area:{name}'></div>"));
        assert_eq!(style.grid.as_ref().expect("grid style").area.as_deref(), Some(name), "grid-area: {name}");
    }
    for keyword in ["span", "auto"] {
        let style = style_of(&format!("<div style='display:grid;grid-area:{keyword}'></div>"));
        assert_eq!(style.grid.as_ref().expect("grid style").area, None, "grid-area: {keyword}");
    }

    let dotted = style_of("<div style='display:grid;grid-template-areas:\"left.right\"'></div>");
    assert_eq!(
        dotted.grid.as_ref().expect("grid style").areas,
        vec![vec![Some("left".to_owned()), None, Some("right".to_owned())]],
    );

    let lopsided = style_of("<div style='display:grid;grid-template-columns:100px 100px;grid-template-areas:\"a a\" \"a b\"'></div>");
    assert!(lopsided.grid.as_ref().expect("grid style").areas.is_empty());

    let split = style_of("<div style='display:grid;grid-area:side;grid-column:1'></div>");
    let grid = split.grid.as_ref().expect("grid style");
    assert_eq!(grid.area.as_deref(), Some("side"));
    assert_eq!(grid.column, (GridLine::Line(1), GridLine::Auto));
    assert_eq!(grid.column_set, (true, true));
    assert_eq!(grid.row_set, (false, false));
}

#[test]
fn grid_template_areas_use_css_whitespace_and_template_names() {
    let nbsp = style_of("<div style='display:grid;grid-template-areas:\"left\u{00a0}right\"'></div>");
    assert_eq!(
        nbsp.grid.as_ref().expect("grid style").areas,
        vec![vec![Some("left\u{00a0}right".to_owned())]],
    );

    let keyword = style_of("<div style='display:grid;grid-template-areas:\"initial side\"'></div>");
    assert_eq!(
        keyword.grid.as_ref().expect("grid style").areas,
        vec![vec![Some("initial".to_owned()), Some("side".to_owned())]],
    );

    let document = Document::empty("d", "Areas", 0.0);
    let plan = document
        .import_html(
            "<style>.a { grid-template-areas: \"left right\" } .a { grid-template-areas: \"left left\" \"left right\" }</style><div class='a'></div>",
            sheet_model::html::Target::Append { parent: None },
        )
        .expect("import");
    let document = document.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
    let styled = StyledTree::build(&document, &document.roots, Env { viewport: (800., 600.) });
    let root = styled.by_id[&document.roots[0]];
    assert_eq!(
        styled.nodes[root].style.grid.as_ref().expect("grid").areas,
        vec![vec![Some("left".to_owned()), Some("right".to_owned())]],
    );

    let document = Document::empty("d", "Areas", 0.0);
    let plan = document
        .import_html(
            "<style>.a { grid-template-areas: \"left right\" } .a { grid-template-areas: initial }</style><div class='a'></div>",
            sheet_model::html::Target::Append { parent: None },
        )
        .expect("import");
    let document = document.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
    let styled = StyledTree::build(&document, &document.roots, Env { viewport: (800., 600.) });
    let root = styled.by_id[&document.roots[0]];
    assert!(styled.nodes[root].style.grid.as_ref().is_none_or(|grid| grid.areas.is_empty()));
}
