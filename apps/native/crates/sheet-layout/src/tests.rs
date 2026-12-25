use sheet_css::{Env, StyledTree};
use sheet_model::Document;

use crate::{Content, Host, Layout, TextRun, layout};

/// Monospace-ish metrics: every char is half the font size wide.
struct Fixed;

impl Host for Fixed {
    fn measure_text(&mut self, run: &TextRun, max_width: Option<f32>) -> (f32, f32) {
        let cw = run.base.size * 0.5;
        let lh = run.base.line_height;
        let total = run.text.chars().count() as f32 * cw;
        match max_width {
            None => (total, lh),
            Some(0.0) => {
                let longest = run.text.split_whitespace().map(|w| w.chars().count()).max().unwrap_or(0) as f32 * cw;
                (longest, lh * run.text.split_whitespace().count().max(1) as f32)
            }
            Some(w) => {
                let lines = (total / w.max(cw)).ceil().max(1.0);
                (total.min(w), lh * lines)
            }
        }
    }
    fn image_size(&mut self, _src: &str) -> Option<(f32, f32)> {
        None
    }
}

fn lay(json: &str) -> (Document, Layout) {
    let Ok(doc) = Document::parse(json) else { panic!("parses") };
    let st = StyledTree::build(&doc, &doc.ordered_roots(), Env { viewport: (1000.0, 800.0) });
    let l = layout(&st, (1000.0, 800.0), &mut Fixed);
    (doc, l)
}

fn rect(l: &Layout, id: &str) -> [f32; 4] {
    l.boxes[l.by_node[id]].rect
}

const CARD: &str = r##"{
  "model":"web","schemaVersion":3,"id":"d","name":"Doc",
  "nodes":{
    "frame":{"kind":"element","id":"frame","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},
      "styles":{"position":"absolute","left":"100px","top":"50px","width":"400px","height":"300px","display":"flex","flex-direction":"column","padding":"20px","gap":"10px","box-sizing":"border-box"}},
    "a":{"kind":"element","id":"a","parentId":"frame","order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"height":"40px"}},
    "b":{"kind":"element","id":"b","parentId":"frame","order":2,"namespace":"html","tag":"p","attributes":{},"styles":{"margin":"0","font-size":"10px","line-height":"20px"}},
    "bt":{"kind":"text","id":"bt","parentId":"b","order":1,"text":"Hello <b>"},
    "bs":{"kind":"element","id":"bs","parentId":"b","order":2,"namespace":"html","tag":"strong","attributes":{},"styles":{}},
    "bst":{"kind":"text","id":"bst","parentId":"bs","order":1,"text":"world"},
    "c":{"kind":"element","id":"c","parentId":"frame","order":3,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"calc(100% - 60px)","flex-grow":"1"}}
  },
  "roots":["frame"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
}"##;

#[test]
fn flex_column_with_text_and_calc() {
    let (_, l) = lay(CARD);
    assert_eq!(rect(&l, "frame"), [100.0, 50.0, 400.0, 300.0]);
    assert_eq!(rect(&l, "a"), [120.0, 70.0, 360.0, 40.0]);
    let b = rect(&l, "b");
    assert_eq!((b[1], b[3]), (120.0, 20.0));
    let p = &l.boxes[l.by_node["b"]];
    let Content::Text(run) = &l.boxes[p.children[0]].content else { panic!("paragraph leaf") };
    // No white space between the text and <strong>, so none between the words.
    assert_eq!(run.text, "Hello <b>world");
    assert!(run.spans.iter().any(|s| s.weight == Some(700.0)));
    let c = rect(&l, "c");
    // 100% of the 360 content width, minus 60.
    assert_eq!(c[2], 300.0);
    // Grows into what is left: 300 - 40 (padding) - 40 - 20 - 2 gaps of 10.
    assert_eq!(c[3], 180.0);
}

#[test]
fn subtree_hit_and_paint_bounds_track_overflow_shadows_and_transforms() {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Bounds",
      "nodes":{
        "visible":{"kind":"element","id":"visible","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},
          "styles":{"position":"absolute","left":"100px","top":"100px","width":"100px","height":"100px","box-shadow":"10px 20px 5px 4px #000"}},
        "out":{"kind":"element","id":"out","parentId":"visible","order":1,"namespace":"html","tag":"div","attributes":{},
          "styles":{"position":"absolute","left":"250px","top":"0px","width":"50px","height":"50px"}},
        "clipped":{"kind":"element","id":"clipped","parentId":null,"order":2,"namespace":"html","tag":"div","attributes":{},
          "styles":{"position":"absolute","left":"500px","top":"100px","width":"100px","height":"100px","overflow":"hidden"}},
        "hidden_child":{"kind":"element","id":"hidden_child","parentId":"clipped","order":1,"namespace":"html","tag":"div","attributes":{},
          "styles":{"position":"absolute","left":"300px","top":"0px","width":"50px","height":"50px"}},
        "moved":{"kind":"element","id":"moved","parentId":null,"order":3,"namespace":"html","tag":"div","attributes":{},
          "styles":{"position":"absolute","left":"0px","top":"0px","width":"40px","height":"40px","transform":"translate(200px, 300px)"}}
      },
      "roots":["visible","clipped","moved"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    let (_, l) = lay(json);
    let vis = &l.boxes[l.by_node["visible"]];
    // Overflow-visible child at x=100+250=350..400 expands hit_bounds beyond 200.
    assert_eq!(vis.hit_bounds, [100.0, 100.0, 400.0, 200.0]);
    // Shadow (+10,+20, blur 5*3=15, spread 4 => outset 19) expands paint_bounds past own rect.
    assert!(vis.paint_bounds[0] <= 91.0 && vis.paint_bounds[3] >= 239.0 && vis.paint_bounds[2] >= 400.0);

    let clip = &l.boxes[l.by_node["clipped"]];
    // Overflow-hidden clamps hit_bounds and paint_bounds to the container's border box.
    assert_eq!(clip.hit_bounds, [500.0, 100.0, 600.0, 200.0]);
    assert_eq!(clip.paint_bounds, [500.0, 100.0, 600.0, 200.0]);

    let moved = &l.boxes[l.by_node["moved"]];
    assert_eq!(moved.hit_bounds, [200.0, 300.0, 240.0, 340.0]);
    assert_eq!(moved.paint_bounds, [200.0, 300.0, 240.0, 340.0]);
}

#[test]
fn bidi_scopes_keep_one_collapsed_space_and_a_block_override_reorders_its_text() {
    use sheet_css::style::Direction;
    let base = Document::empty("d", "D", 0.0);
    let html = r#"<p>a <bdi> </bdi>b</p><p style="direction:rtl;unicode-bidi:bidi-override">abc</p><p style="unicode-bidi:plaintext">שלום world</p>"#;
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = base.apply(&sheet_model::Transaction::new("T", plan.operations)).expect("apply").document;
    let st = StyledTree::build(&doc, &doc.ordered_roots(), Env { viewport: (1000.0, 800.0) });
    let l = layout(&st, (1000.0, 800.0), &mut Fixed);
    let runs: Vec<_> = l.boxes.iter().filter_map(|b| match &b.content { Content::Text(run) => Some(run.as_ref().clone()), _ => None }).collect();
    let visible = |run: &TextRun| run.text.chars().filter(|&c| !crate::text::is_bidi_control(c)).collect::<String>();
    assert_eq!(visible(&runs[0]), "a b", "{:?}", runs[0].text);
    assert_eq!(runs[1].text, "\u{202E}abc\u{202C}");
    assert_eq!(runs[2].direction, Direction::Rtl);
}

#[test]
fn pre_text_takes_one_line_per_line_break() {
    /// Every character half the font size wide, and every `\n` a new line.
    struct Lines;

    impl Host for Lines {
        fn measure_text(&mut self, run: &TextRun, max_width: Option<f32>) -> (f32, f32) {
            let w = run.text.chars().count() as f32 * run.base.size * 0.5;
            let lines = run.text.split('\n').count().max(1) as f32;
            (max_width.map_or(w, |max| w.min(max)), run.base.line_height * lines)
        }
        fn image_size(&mut self, _src: &str) -> Option<(f32, f32)> {
            None
        }
    }

    let base = Document::empty("d", "Pre", 0.0);
    let html = "<pre>a\nb\nc</pre><pre>a</pre><p>a\nb\nc</p>";
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = base.apply(&sheet_model::Transaction::new("Import", plan.operations)).expect("apply").document;
    let st = StyledTree::build(&doc, &doc.ordered_roots(), Env { viewport: (1000.0, 800.0) });
    let l = layout(&st, (1000.0, 800.0), &mut Lines);
    let pre = &l.boxes[l.by_node[&plan.roots[0]]];
    let Content::Text(run) = &l.boxes[pre.children[0]].content else { panic!("paragraph leaf") };
    assert_eq!(run.text, "a\nb\nc");
    assert!(!run.wrap, "a <pre> does not wrap");
    let three = pre.rect[3];
    let one = rect(&l, &plan.roots[1])[3];
    assert!((three - 3.0 * one).abs() <= 1.0, "one line per line break, so three lines are three lines tall: {three} vs {one}");
    assert!((rect(&l, &plan.roots[2])[3] - one).abs() <= 1.0, "a <p> still collapses onto one line");
}

#[test]
fn order_puts_flex_and_grid_items_in_order_modified_document_order() {
    // A browser lays flex and grid items out, and paints them, in order-modified document
    // order: the lowest `order` first, ties in document order (Flexbox §4.3 and §5.4,
    // Grid §6.4). `order` is computed from CSS; layout has to apply it.
    let flex = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Order",
      "nodes":{
        "row":{"kind":"element","id":"row","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},
          "styles":{"width":"300px","height":"40px","display":"flex","gap":"10px"}},
        "a":{"kind":"element","id":"a","parentId":"row","order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"50px","height":"20px"}},
        "b":{"kind":"element","id":"b","parentId":"row","order":2,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"50px","height":"20px"}},
        "c":{"kind":"element","id":"c","parentId":"row","order":3,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"50px","height":"20px","order":"-1"}}
      },
      "roots":["row"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    let (_, l) = lay(flex);
    assert_eq!(rect(&l, "c"), [0.0, 0.0, 50.0, 20.0]);
    assert_eq!(rect(&l, "a"), [60.0, 0.0, 50.0, 20.0]);
    assert_eq!(rect(&l, "b"), [120.0, 0.0, 50.0, 20.0]);
    // Painting follows the same order, so the row's first child box is `c`.
    let row = l.by_node["row"];
    assert_eq!(l.boxes[row].children, vec![l.by_node["c"], l.by_node["a"], l.by_node["b"]]);

    let grid = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Order",
      "nodes":{
        "grid":{"kind":"element","id":"grid","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},
          "styles":{"width":"300px","display":"grid","grid-template-columns":"repeat(3, 100px)"}},
        "a":{"kind":"element","id":"a","parentId":"grid","order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"height":"20px"}},
        "b":{"kind":"element","id":"b","parentId":"grid","order":2,"namespace":"html","tag":"div","attributes":{},"styles":{"height":"20px"}},
        "c":{"kind":"element","id":"c","parentId":"grid","order":3,"namespace":"html","tag":"div","attributes":{},"styles":{"height":"20px","order":"-2"}}
      },
      "roots":["grid"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    let (_, l) = lay(grid);
    assert_eq!(rect(&l, "c"), [0.0, 0.0, 100.0, 20.0]);
    assert_eq!(rect(&l, "a"), [100.0, 0.0, 100.0, 20.0]);
    assert_eq!(rect(&l, "b"), [200.0, 0.0, 100.0, 20.0]);
}

#[test]
fn an_rtl_flex_container_lays_items_out_by_order_first_then_direction() {
    // `order` decides the sequence and the container's writing direction decides where that
    // sequence starts: under `direction: rtl` the first item takes the rightmost slot
    // (Flexbox §5.4, CSS Writing Modes §2). Upstream's bidi support and this sort meet here.
    let rtl = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Order",
      "nodes":{
        "row":{"kind":"element","id":"row","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},
          "styles":{"width":"300px","height":"40px","display":"flex","gap":"10px","direction":"rtl"}},
        "a":{"kind":"element","id":"a","parentId":"row","order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"50px","height":"20px"}},
        "b":{"kind":"element","id":"b","parentId":"row","order":2,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"50px","height":"20px"}},
        "c":{"kind":"element","id":"c","parentId":"row","order":3,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"50px","height":"20px","order":"-1"}}
      },
      "roots":["row"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    let (_, l) = lay(rtl);
    // `c` sorts first, so it takes the rightmost slot; `a` and `b` follow leftwards.
    assert_eq!(rect(&l, "c"), [250.0, 0.0, 50.0, 20.0]);
    assert_eq!(rect(&l, "a"), [190.0, 0.0, 50.0, 20.0]);
    assert_eq!(rect(&l, "b"), [130.0, 0.0, 50.0, 20.0]);
}

#[test]
fn an_inline_block_takes_a_percentage_of_its_containers_height() {
    let base = Document::empty("d", "D", 0.0);
    let html = r#"<div data-name="photo" style="width:200px;height:120px"><div data-name="full" style="display:inline-block;width:100%;height:100%"><div data-name="fill" style="height:100%"></div></div></div>
        <div data-name="auto" style="width:200px"><div data-name="content" style="display:inline-block;width:50px;height:100%"><div style="height:30px"></div></div></div>
        <div data-name="mixed" style="width:200px;height:120px"><div data-name="half" style="display:inline-block;width:50px;height:100%"><div style="height:30px"></div></div><div data-name="below" style="height:10px"></div></div>"#;
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = base.apply(&sheet_model::Transaction::new("T", plan.operations)).expect("apply").document;
    let st = StyledTree::build(&doc, &doc.ordered_roots(), Env { viewport: (1000.0, 800.0) });
    let l = layout(&st, (1000.0, 800.0), &mut Fixed);
    let named = |name: &str| {
        let id = doc.nodes.iter().find_map(|(id, n)| match n {
            sheet_model::Node::Element(e) if e.attributes.get("data-name").is_some_and(|v| v == name) => Some(id),
            _ => None,
        }).expect("layer");
        l.boxes[l.by_node[id]].rect
    };
    assert_eq!((named("full")[2], named("full")[3]), (200.0, 120.0));
    assert_eq!(named("fill")[3], 120.0);
    // Without a height to take a share of, it stays as tall as its content.
    assert_eq!((named("content")[3], named("auto")[3]), (30.0, 30.0));
    // A block below the inline content keeps its place.
    assert_eq!(named("below")[1] - named("mixed")[1], named("half")[3]);
}

#[test]
fn a_box_keeps_the_padding_its_percentages_resolve_to() {
    let json = r##"{
      "model":"web","schemaVersion":3,"id":"d","name":"Padding",
      "nodes":{
        "frame":{"kind":"element","id":"frame","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"position":"relative","width":"200px","height":"90px"}},
        "a":{"kind":"element","id":"a","parentId":"frame","order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"50px","height":"20px","padding":"10% 5px 2.5px 5%"}},
        "plain":{"kind":"element","id":"plain","parentId":"frame","order":2,"namespace":"html","tag":"div","attributes":{},"styles":{"height":"10px"}},
        "out":{"kind":"element","id":"out","parentId":"frame","order":3,"namespace":"html","tag":"div","attributes":{},"styles":{"position":"absolute","width":"50px","height":"20px","padding":"1%"}},
        "pic":{"kind":"element","id":"pic","parentId":"frame","order":4,"namespace":"html","tag":"img","attributes":{"src":"asset:a"},"styles":{"display":"block","width":"50px","height":"20px","padding":"0 25%"}}
      },
      "roots":["frame"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
    }"##;
    let (_, l) = lay(json);
    let padding = |id: &str| l.boxes[l.by_node[id]].padding;
    // All four sides are of the width of the box around it, not of its own or of any height.
    assert_eq!(padding("a"), [20.0, 5.0, 2.5, 10.0]);
    assert_eq!((padding("plain"), padding("pic")), ([0.0; 4], [0.0, 50.0, 0.0, 50.0]));
    assert_eq!(padding("out"), [2.0; 4]);
}
