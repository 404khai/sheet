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

/// Lays out `html` on an empty 1000×800 page; ids are the `id` attributes.
fn lay_html(html: &str) -> (Document, Layout) {
    let base = Document::empty("d", "D", 0.0);
    let plan = base.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
    let doc = base.apply(&sheet_model::Transaction::new("Import", plan.operations)).expect("apply").document;
    let st = StyledTree::build(&doc, &doc.ordered_roots(), Env { viewport: (1000.0, 800.0) });
    let l = layout(&st, (1000.0, 800.0), &mut Fixed);
    (doc, l)
}

fn named((doc, l): &(Document, Layout), name: &str) -> [f32; 4] {
    let id = doc.nodes.keys().find(|id| doc.element(id).is_some_and(|e| e.attributes.get("id").is_some_and(|v| v == name)));
    rect(l, id.unwrap_or_else(|| panic!("#{name}")))
}

#[test]
fn positioned_edges_keep_fractional_sizes_and_ancestor_offsets() {
    let page = lay_html(
        r#"<main style="position:absolute;left:0;top:0;width:200px;height:100px">
        <div style="position:absolute;left:10.5px;top:3.25px;width:100px;height:60px">
            <div id="rule" style="position:absolute;left:0;top:1.25px;width:0.5px;height:20.5px"></div>
            <div id="bar" style="position:absolute;left:0.25px;right:0.5px;bottom:1px;height:0.5px"></div>
            <div id="label" style="position:absolute;left:1.25px;top:4.5px;width:50px;line-height:16.5px">Label</div>
        </div></main>"#,
    );
    assert_eq!(named(&page, "rule"), [10.5, 4.5, 0.5, 20.5]);
    assert_eq!(named(&page, "bar"), [10.75, 61.75, 99.25, 0.5]);
    let text = page.1.boxes.iter().find(|b| matches!(b.content, Content::Text(_))).expect("text leaf");
    assert_eq!(&text.rect[..2], &[11.75, 7.75]);
}

#[test]
fn fixed_box_keeps_subpixel_content_and_bounds() {
    let (_, layout) = lay_html(r#"<div style="position:fixed;left:8.5px;top:12.25px;width:10.5px;height:8.5px;padding:0.25px;box-sizing:border-box"></div>"#);
    let b = &layout.boxes[layout.boxes[0].children[0]];
    assert_eq!(b.rect, [8.5, 12.25, 10.5, 8.5]);
    assert_eq!(b.content_size, (10.0, 8.0));
    assert_eq!(b.hit_bounds, [8.5, 12.25, 19.0, 20.75]);
    assert_eq!(b.paint_bounds, b.hit_bounds);
}

#[test]
fn auto_margin_with_zero_free_space_stays_rounded() {
    let page = lay_html(
        r#"<main style="position:absolute;left:0;top:0;width:100px;height:100px">
        <div id="box" style="position:absolute;left:0.25px;right:0.25px;top:0.25px;bottom:0.25px;width:99.5px;height:99.5px;margin:auto"></div>
        </main>"#,
    );
    assert_eq!(named(&page, "box"), [0.0, 0.0, 100.0, 100.0]);
}

#[test]
fn end_anchored_percentage_size_keeps_edge_aligned() {
    let page = lay_html(
        r#"<main style="position:absolute;left:0;top:0;width:101px;height:101px">
        <div id="h" style="position:absolute;right:0;top:0;width:25%;height:10px"></div>
        <div id="v" style="position:absolute;left:0;bottom:0;width:10px;height:25%"></div>
        </main>"#,
    );
    let h = named(&page, "h");
    let v = named(&page, "v");
    assert_eq!(h[0] + h[2], 101.0);
    assert_eq!(h[0], h[0].round());
    assert_eq!(v[1] + v[3], 101.0);
    assert_eq!(v[1], v[1].round());
}

#[test]
fn top_level_board_keeps_rounded_extent() {
    let page = lay_html(
        r#"<main id="board" style="position:absolute;left:10.5px;top:20.25px;width:100.5px;height:50.5px"></main>"#,
    );
    let [x, y, w, h] = named(&page, "board");
    assert_eq!((x, y, w, h), (x.round(), y.round(), w.round(), h.round()));
    assert_eq!([x, y, w, h], [11.0, 20.0, 100.0, 51.0]);
}

#[test]
fn trailing_and_stretched_children_align_inside_rounded_board() {
    let page = lay_html(
        r#"<main id="board" style="position:absolute;left:10.5px;top:10.5px;width:100.5px;height:100.5px">
        <div id="corner" style="position:absolute;right:0;bottom:0;width:10.5px;height:10.5px"></div>
        <div id="stretch" style="position:absolute;left:1px;right:2px;top:3px;bottom:4px">
            <div id="inner" style="width:100%;height:100%"></div>
        </div>
        </main>"#,
    );
    let board = named(&page, "board");
    let corner = named(&page, "corner");
    let stretch = named(&page, "stretch");
    let inner = named(&page, "inner");
    assert_eq!(board, [11.0, 11.0, 100.0, 100.0]);
    assert_eq!(corner, [100.5, 100.5, 10.5, 10.5]);
    assert_eq!(corner[0] + corner[2], board[0] + board[2]);
    assert_eq!(corner[1] + corner[3], board[1] + board[3]);
    assert_eq!(stretch, [12.0, 14.0, 97.0, 93.0]);
    assert_eq!(stretch[0] + stretch[2], board[0] + board[2] - 2.0);
    assert_eq!(stretch[1] + stretch[3], board[1] + board[3] - 4.0);
    assert_eq!(inner, stretch);
}

#[test]
fn flow_child_aligns_inside_fractional_positioned_parent() {
    for (left, width) in [(10.5, 100.5), (10.25, 100.25)] {
        let page = lay_html(&format!(
            r#"<main style="position:absolute;left:0;top:0;width:200px;height:100px">
            <div id="parent" style="position:absolute;left:{left}px;top:0;width:{width}px;height:20px">
                <div id="child" style="width:100%;height:20px"></div>
            </div></main>"#
        ));
        let p = named(&page, "parent");
        let c = named(&page, "child");
        assert_eq!(p, [left, 0.0, width, 20.0]);
        assert_eq!(c, [left, 0.0, width, 20.0]);
        assert_eq!(c[0] + c[2], p[0] + p[2]);
    }
    let padded = lay_html(
        r#"<main style="position:absolute;left:0;top:0;width:200px;height:100px">
        <div id="parent" style="position:absolute;left:10.5px;top:0;width:100px;height:20px;padding:0 0.25px;box-sizing:border-box">
            <div id="child" style="width:100%;height:20px"></div>
        </div></main>"#,
    );
    let p = named(&padded, "parent");
    let c = named(&padded, "child");
    assert_eq!(p, [10.5, 0.0, 100.0, 20.0]);
    assert_eq!(c, [10.75, 0.0, 99.5, 20.0]);
}

#[test]
fn math_functions_resolve_against_the_containing_block() {
    for (container, value, want) in [
        (400, "clamp(120px, 10%, 300px)", 120.0),
        (400, "clamp(120px, 50%, 300px)", 200.0),
        (800, "clamp(120px, 50%, 300px)", 300.0),
        (390, "min(100% - 32px, 1200px)", 358.0),
        (400, "max(50%, 300px)", 300.0),
        (400, "min(100% - 40px, 60%, 500px)", 240.0),
        (400, "calc(100% - 50px)", 350.0),
        // Below zero is zero.
        (400, "calc(50% - 300px)", 0.0),
        (400, "min(10%, 100% - 500px)", 0.0),
    ] {
        let page = lay_html(&format!(
            r#"<div style="width:{container}px;height:{container}px"><div id="size" style="width:{value};height:{value}"></div>
            <div id="max" style="max-width:{value};height:1px"></div><div id="min" style="width:0;min-width:{value};height:1px"></div>
            <div style="display:flex"><div id="basis" style="flex:0 0 {value};height:1px"></div></div></div>"#
        ));
        let [_, _, w, h] = named(&page, "size");
        assert_eq!((w, h), (want, want), "{value} in a {container}px box");
        for limit in ["max", "min", "basis"] {
            assert_eq!(named(&page, limit)[2], want, "{limit}: {value} in a {container}px box");
        }
    }
}

#[test]
fn percentages_in_math_are_of_the_box_css_says() {
    // Padding is of the container's width on every side.
    let padded = lay_html(r#"<div style="width:400px;height:100px"><div id="box" style="padding:min(10%, 24px) 0 0 calc(10px + 5%)"><div id="in" style="height:10px"></div></div></div>"#);
    let ([x, y, ..], inside) = (named(&padded, "box"), named(&padded, "in"));
    assert_eq!([inside[0] - x, inside[1] - y, inside[2]], [30.0, 24.0, 370.0]);

    // An absolute box's percentages are of the padding box around it, padding included.
    for sizing in ["border-box", "content-box"] {
        let width = if sizing == "border-box" { 400 } else { 320 };
        let pinned = lay_html(&format!(
            r#"<div id="outer" style="position:relative;width:{width}px;height:200px;padding:40px;box-sizing:{sizing}">
            <div id="pin" style="position:absolute;left:calc(50% - 20px);top:min(50%, 300px);width:clamp(20px, 50%, 300px);height:10px"></div>
            <div id="end" style="position:absolute;right:max(10%, 4px);bottom:calc(10px - 5%);width:10px;height:10px"></div></div>"#
        ));
        let [x, y, w, h] = named(&pinned, "outer");
        assert_eq!(w, 400.0);
        assert_eq!(named(&pinned, "pin"), [x + 180.0, y + h / 2.0, 200.0, 10.0], "{sizing}");
        let [ex, ey, ..] = named(&pinned, "end");
        assert_eq!([x + w - ex - 10.0, y + h - ey - 10.0], [40.0, 10.0 - h * 0.05], "{sizing}");
    }

    // A grid item's are of its cell, not of the whole grid.
    let grid = lay_html(
        r#"<div style="display:grid;grid-template-columns:200px 200px;width:420px;gap:20px">
        <div id="cell" style="width:min(100%, 320px);height:10px"></div><div id="calc" style="width:calc(100% - 50px);height:10px"></div></div>"#,
    );
    assert_eq!((named(&grid, "cell")[2], named(&grid, "calc")[2]), (200.0, 150.0));

    // Margins, gaps and tracks take the same math, and only margins go below zero.
    let spaced = lay_html(
        r#"<div id="outer" style="width:400px"><div id="margin" style="margin-left:clamp(10px, 5%, 100px);height:10px"></div>
        <div id="out" style="margin-left:calc(5% - 50px);height:10px"></div>
        <div style="display:flex;column-gap:min(10%, 100px)"><div style="width:50px;height:10px"></div><div id="gap" style="width:50px;height:10px"></div></div>
        <div style="display:flex;column-gap:calc(5% - 50px)"><div style="width:50px;height:10px"></div><div id="shut" style="width:50px;height:10px"></div></div>
        <div style="display:grid;grid-template-columns:min(25%, 300px) minmax(clamp(10px, 50%, 120px), 1fr)"><div style="height:10px"></div><div id="track" style="height:10px"></div></div></div>"#,
    );
    let x = named(&spaced, "outer")[0];
    assert_eq!(["margin", "out", "gap", "shut"].map(|name| named(&spaced, name)[0] - x), [20.0, -30.0, 90.0, 50.0]);
    let track = named(&spaced, "track");
    assert_eq!((track[0] - x, track[2]), (100.0, 300.0));

    // A relative offset moves the box without moving its siblings.
    let shifted = lay_html(
        r#"<div id="outer" style="width:400px;height:100px"><div id="rel" style="position:relative;left:min(10%, 60px);top:max(10%, 4px);height:10px"></div>
        <div id="back" style="position:relative;right:calc(5% + 1px);top:3.5px;height:10px"></div><div id="next" style="height:10px"></div></div>"#,
    );
    let [x, y, ..] = named(&shifted, "outer");
    assert_eq!(named(&shifted, "rel")[..2], [x + 40.0, y + 10.0]);
    assert_eq!(named(&shifted, "back")[..2], [x - 21.0, y + 13.5]);
    assert_eq!(named(&shifted, "next")[..2], [x, y + 20.0]);
}

#[test]
fn columns_that_repeat_to_fit_take_a_math_minimum() {
    let columns = |width: u32| {
        let page = lay_html(&format!(
            r#"<div style="display:grid;width:{width}px;grid-template-columns:repeat(auto-fit, minmax(min(100%, 200px), 1fr))">
            <div id="a" style="height:10px"></div><div id="b" style="height:10px"></div></div>"#
        ));
        (named(&page, "a")[2], named(&page, "a")[1] == named(&page, "b")[1])
    };
    assert_eq!(columns(500), (250.0, true));
    assert_eq!(columns(300), (300.0, false));
    // Narrower than a column: the column gives in, where a plain 200px would stick out.
    assert_eq!(columns(150), (150.0, false));
}

/// CSS counts the percentages of padding and `min-width` as 0 while it works out a width they
/// are of. The points beside them still count.
#[test]
fn a_box_that_hugs_its_content_makes_room_for_the_points_in_math() {
    for parent in ["display:flex", "display:flex;flex-direction:column", "display:block", "display:grid"] {
        let hug = |child: &str| named(&lay_html(&format!(
            r#"<div id="hug" style="position:absolute;{parent}"><div style="height:10px;{child}"><div style="width:300px"></div></div></div>"#
        )), "hug")[2];
        for (math, points, want) in [
            ("padding:0 calc(20px + 5%)", "padding:0 20px", 340.0),
            ("padding:0 max(12px, 5%)", "padding:0 12px", 324.0),
            ("min-width:calc(380px + 10%)", "min-width:380px", 380.0),
            ("width:100px;box-sizing:border-box;padding:0 calc(20px + 5%)", "width:100px;box-sizing:border-box;padding:0 20px", 100.0),
            // The points add to a content box's own width.
            ("width:100px;padding:0 calc(20px + 5%)", "width:100px;padding:0 20px", 140.0),
            ("max-width:100px;padding:0 calc(20px + 5%)", "max-width:100px;padding:0 20px", 140.0),
            ("min-width:400px;padding:0 calc(20px + 5%)", "min-width:400px;padding:0 20px", 440.0),
        ] {
            assert_eq!((hug(math), hug(points)), (want, want), "{parent}: {math}");
        }
    }
    // A column that fits its content does the same in a grid whose own width is known.
    let grid = lay_html(
        r#"<div id="grid" style="display:grid;width:400px;grid-template-columns:auto 1fr"><div id="item" style="width:100px;height:10px;padding:0 calc(20px + 5%)"></div><div id="next"></div></div>"#,
    );
    assert_eq!(named(&grid, "next")[0] - named(&grid, "grid")[0], 140.0);
    assert_eq!(named(&grid, "item")[2], 154.0, "5% is of the 140px column");
    // Once the width is known, the percentages are of it.
    let page = lay_html(r#"<div id="hug" style="position:absolute"><div style="width:200px;height:10px"></div><div id="in" style="height:10px;padding-left:calc(20px + 5%)"></div></div>"#);
    let inside = &page.1.boxes[page.1.by_node[page.0.nodes.keys().find(|id| page.0.element(id).is_some_and(|e| e.attributes.get("id").is_some_and(|v| v == "in"))).expect("in")]];
    assert_eq!((named(&page, "hug")[2], inside.padding[3]), (200.0, 30.0));
}

/// Lines past a limit are dropped after a first layout. The second must come out as if they had
/// never been there, whatever boxes are around them.
#[test]
fn lines_past_a_limit_leave_no_size_behind_in_the_boxes_around_them() {
    let wraps = [
        "", "margin:10px 0", "margin:-3px 0 7px", "display:flex", "display:flex;flex-direction:column", "display:grid", "overflow:hidden",
        "padding:calc(1px + 1%) 0", "min-height:min(5%, 4px)", "width:fit-content", "position:relative", "position:absolute",
    ];
    let (split, dot) = (r#"<div style="height:0"></div>"#, r#"<span style="display:inline-block;width:120px;height:14px"></span>"#);
    for (limit, all, kept) in [
        // The first text takes the only line, so the rest go.
        (1, format!("one{split}two{split}three"), format!("one{split}{split}")),
        // The second text wraps, and only one of its lines is left to it.
        (2, format!("one{split}{long}", long = "word ".repeat(12)), format!("one{split}two")),
        // A row that takes the only line, so what is below it goes.
        (1, format!("{dot}{split}two"), format!("{dot}{split}")),
        // A row that wraps onto a second line, which goes.
        (1, format!("{dot}{dot}{dot}"), dot.to_owned()),
    ] {
        for (outer, inner) in wraps.iter().flat_map(|outer| wraps.map(|inner| (outer, inner))) {
            let page = |limit: &str, content: &str| {
                let page = lay_html(&format!(
                    r#"<div id="page" style="position:absolute;width:200px"><div id="outer" style="{outer}"><div id="inner" style="{inner}">
                    <div id="limited" style="{limit};flex:none;width:200px;font-size:10px;line-height:20px">{content}</div></div></div><div id="below" style="height:5px"></div></div>"#
                ));
                ["page", "outer", "inner", "limited", "below"].map(|name| named(&page, name))
            };
            assert_eq!(page(&format!("line-clamp:{limit}"), &all), page("", &kept), "{all} in {inner:?} in {outer:?}");
        }
    }
}

#[test]
fn percentages_on_a_page_its_content_grew_are_of_the_grown_page() {
    let page = lay_html(
        r#"<div style="position:static;height:3000px"></div><div id="pin" style="position:absolute;left:min(50%, 90px);top:calc(50% + 10px);width:clamp(40px, 25%, 200px);height:10%"></div>
        <div id="end" style="position:absolute;left:0;bottom:max(1%, 5px);width:10px;height:10px"></div>"#,
    );
    assert_eq!(page.1.size, (1000.0, 3000.0));
    assert_eq!(named(&page, "pin"), [90.0, 1510.0, 200.0, 300.0]);
    assert_eq!(named(&page, "end")[1], 3000.0 - 30.0 - 10.0);
}

/// CSS counts the percentages in a margin as 0 while it works out how wide the content is, and
/// the points beside them in full. Then they are of the width that came out.
#[test]
fn a_box_that_hugs_its_content_makes_room_for_the_points_in_margins() {
    for parent in ["display:flex", "display:flex;flex-direction:column", "display:block", "display:grid"] {
        for (margin, points, want) in [
            ("max(20px, 1%)", "20px", 140.0),
            ("calc(20px + 5%)", "20px", 140.0),
            ("clamp(10px, 5%, 30px)", "10px", 120.0),
            ("min(20px, 5%)", "0", 100.0),
            ("calc(-10px - 5%)", "-10px", 80.0),
            ("max(-10px, 1% - 30px)", "-10px", 80.0),
        ] {
            let hug = |margin: &str| named(&lay_html(&format!(
                r#"<div id="hug" style="position:absolute;{parent}"><div style="height:10px;margin:0 {margin}"><div style="width:100px"></div></div></div>"#
            )), "hug")[2];
            assert_eq!((hug(margin), hug(points)), (want, want), "{parent}: {margin}");
        }
    }
}

#[test]
fn margins_in_a_box_that_hugs_its_content_are_of_the_width_it_ends_up_with() {
    for parent in ["display:flex", "display:flex;flex-direction:column", "display:block", "display:grid"] {
        let page = lay_html(&format!(
            r#"<div id="hug" style="position:absolute;left:0;top:0;{parent}"><div style="height:10px;flex:none"><div style="width:400px"></div></div>
            <div id="in" style="height:10px;width:20px;flex:none;margin:calc(4px + 1%) max(20px, 10%)"></div></div>"#
        ));
        let ([_, _, w, h], [x, y, ..]) = (named(&page, "hug"), named(&page, "in"));
        // Only the row puts them side by side. The points are what the content needs room for.
        let row = parent == "display:flex";
        assert_eq!(w, if row { 460.0 } else { 400.0 }, "{parent}");
        let (across, down) = (w / 10.0, 4.0 + w / 100.0);
        let (before, above) = if row { (400.0, 0.0) } else { (0.0, 10.0) };
        assert_eq!((x, y), (before + across, (above + down).round()), "{parent}");
        assert_eq!(h, (above + down * 2.0 + 10.0).round(), "{parent}: as tall as the margins it ends up with");
    }

    // Text wraps in what its margins leave of the final width: 160 points of 200.
    for parent in ["display:flex", "display:flex;flex-direction:column", "display:block", "display:grid"] {
        let page = lay_html(&format!(
            r#"<div id="hug" style="position:absolute;max-width:200px;font-size:10px;line-height:20px;{parent}"><p style="margin:0 calc(10px + 5%)">{}</p></div>"#,
            "word ".repeat(8)
        ));
        assert_eq!(named(&page, "hug")[2..], [200.0, 40.0], "{parent}");
    }
}

/// The numbers are what Chrome comes to.
#[test]
fn boxes_that_hug_boxes_with_math_margins_nest() {
    let content = r#"<div style="width:100px;height:10px"></div>"#;
    let page = |body: String| lay_html(&body.replace("CONTENT", content));
    // Hugging within a least and a greatest width.
    let bounded = page(r#"<div id="hug" style="position:absolute;display:flex;min-width:50px;max-width:700px"><div style="margin:0 max(20px, 1%)">CONTENT</div></div>"#.into());
    assert_eq!(named(&bounded, "hug")[2..], [140.0, 10.0]);
    // An item with a width of its own gives way down to what its content needs.
    let item = page(r#"<div style="position:absolute;display:flex;width:60px"><div id="item" style="display:flex;width:300px"><div style="flex:none;margin:0 max(20px, 1%)">CONTENT</div></div></div>"#.into());
    assert_eq!(named(&item, "item")[2..], [140.0, 10.0]);
    // Margins above and below are of the width each hug comes out with: 140 around 120.
    let nested = page(r#"<div id="hug" style="position:absolute;left:0;top:0;display:flex"><div id="inner" style="display:flex;margin:0 calc(10px + 5%)"><div id="item" style="margin:calc(4px + 10%) calc(10px + 5%)">CONTENT</div></div></div>"#.into());
    assert_eq!(["hug", "inner", "item"].map(|name| named(&nested, name)), [[0.0, 0.0, 140.0, 42.0], [17.0, 0.0, 120.0, 42.0], [33.0, 16.0, 100.0, 10.0]]);
}

/// Items of a row are as wide as their content and the padding they end up with, whether the row
/// is a flex box or a line of inline blocks.
#[test]
fn a_row_makes_room_for_the_padding_its_width_gives_its_items() {
    let item = |row: &str, style: &str| named(&lay_html(&format!(
        r#"<div style="position:absolute;{row}"><b style="display:inline-block;width:10px"></b><b id="item" style="{style}"><i style="display:block;width:100px;height:10px"></i></b></div>"#
    )), "item")[2];
    for (row, style) in [("width:200px;display:flex", "flex:none"), ("width:200px;display:flex", ""), ("width:200px", "display:inline-block")] {
        for (padding, want) in [("0 min(10%, 12px)", 124.0), ("0 10%", 140.0), ("0 calc(2px + 5%) 0 max(3px, 10%)", 132.0), ("0 12px", 124.0)] {
            assert_eq!(item(row, &format!("{style};padding:{padding}")), want, "{row};{style}: {padding}");
        }
    }
    // Of the room inside the row's own padding and border.
    let row = "box-sizing:border-box;width:240px;padding:0 5px;border:solid;border-width:0 15px;display:flex";
    assert_eq!(item(row, "padding:0 10%"), 140.0);
}

#[test]
fn a_field_keeps_the_width_of_its_text_beside_math_padding() {
    let field = |outer: &str, padding: &str| {
        let page = lay_html(&format!(r#"<div id="outer" style="position:absolute;{outer}"><input id="field" style="display:block;box-sizing:border-box;border:0;padding:{padding}"></div>"#));
        (named(&page, "outer")[2], named(&page, "field")[2])
    };
    for (padding, points) in [("0 min(10%, 12px)", "0 12px"), ("0 max(4px, 10%)", "0 20px"), ("0 calc(2px + 5%)", "0 12px")] {
        assert_eq!(field("width:200px", padding), field("width:200px", points), "{padding}");
    }
    assert_eq!(field("width:200px", "0 min(10%, 12px)"), (200.0, 174.0));
    // The box around it hugs the points alone. The padding is then of the width that gave.
    assert_eq!(field("", "0 calc(5px + 5%)"), (160.0, 176.0));
}

#[test]
fn identical_style_and_box_indices_share_storage_without_aliasing_anonymous_rows() {
    use std::sync::Arc;
    let doc = Document::empty("d", "Indices", 0.);
    for (html, shared) in [
        ("<main><div></div><div></div></main>", true),
        ("<main><div style='display:none'></div><div></div></main>", false),
        ("<main>Title<div></div></main>", false),
        ("<main><div style='display:contents'><div></div></div></main>", false),
    ] {
        let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("html");
        let doc = doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
        let st = StyledTree::build(&doc, &doc.ordered_roots(), Env { viewport: (1000., 800.) });
        let l = layout(&st, (1000., 800.), &mut Fixed);
        assert_eq!(Arc::ptr_eq(&st.by_id, &l.by_node), shared, "{html}");
        let mut expected = std::collections::HashMap::new();
        for (i, b) in l.boxes.iter().enumerate() {
            if !b.anonymous && let Some(id) = st.nodes[b.styled].node_id() {
                expected.insert(id.to_owned(), i);
            }
        }
        assert_eq!(*l.by_node, expected);
    }
}

#[test]
fn capitalize_starts_each_word_after_punctuation() {
    use sheet_css::style::TextTransform;
    let got = crate::text::transform("hello-world foo.bar (baz) 'qux' foo's can\u{2019}t cafe\u{301}ine co\u{00AD}op 3d a_b", TextTransform::Capitalize);
    assert_eq!(got, "Hello-World Foo.Bar (Baz) 'Qux' Foo's Can\u{2019}t Cafe\u{301}ine Co\u{00AD}op 3d A_b");
}

#[test]
fn grid_named_areas_and_placement_shorthands_place_items() {
    let page = lay_html(
        r#"<div id="grid" style="display:grid;width:300px;grid-template-columns:100px 100px 100px;grid-template-rows:40px 40px 40px;grid-template-areas:'head head side' 'main main side'">
        <div id="head" style="grid-area:head"></div>
        <div id="main" style="grid-area:main"></div>
        <div id="side" style="grid-area:side"></div>
        <div id="wide" style="grid-column:1 / 3;grid-row:3 / span 1"></div></div>"#,
    );
    let [x, y, ..] = named(&page, "grid");
    assert_eq!(named(&page, "head"), [x, y, 200.0, 40.0]);
    assert_eq!(named(&page, "main"), [x, y + 40.0, 200.0, 40.0]);
    assert_eq!(named(&page, "side"), [x + 200.0, y, 100.0, 80.0]);
    assert_eq!(named(&page, "wide"), [x, y + 80.0, 200.0, 40.0]);
}

#[test]
fn grid_template_areas_create_explicit_tracks() {
    let page = lay_html(
        r#"<div id="grid" style="display:grid;width:100px;grid-template-areas:'a' 'b';grid-auto-rows:40px">
        <div id="a" style="grid-area:a"></div></div>"#,
    );
    let [_, _, _, height] = named(&page, "grid");
    assert_eq!(height, 80.0);
}

#[test]
fn grid_named_areas_resolve_through_contents_and_keep_explicit_edges() {
    let page = lay_html(
        r#"<div id="grid" style="display:grid;width:300px;grid-template-columns:100px 100px 100px;grid-template-rows:40px 40px 40px;grid-template-areas:'head head side' 'main main side'">
        <div style="display:contents"><div id="head" style="grid-area:head"></div></div>
        <div id="side" style="grid-area:side;grid-column:1"></div></div>"#,
    );
    let [x, y, ..] = named(&page, "grid");
    assert_eq!(named(&page, "head"), [x, y, 200.0, 40.0]);
    assert_eq!(named(&page, "side"), [x, y, 100.0, 80.0]);
}
