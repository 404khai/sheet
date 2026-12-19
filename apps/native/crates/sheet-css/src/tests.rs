use sheet_model::Document;

use crate::cascade::{Env, StyledTree};
use crate::color::Rgba;
use crate::length::Length;
use crate::style::{Display, FlexDirection};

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
