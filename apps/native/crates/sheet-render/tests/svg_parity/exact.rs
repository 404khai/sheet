//! What the file says, against CSS worked out by hand in `f64`.

use std::collections::BTreeSet;
use std::sync::Arc;

use roxmltree::{Document, Node};
use sheet_model::{Document as Design, Node as Layer};
use sheet_render::vector::{SvgOptions, VectorExport, svg, svg_filtered, svg_with};
use sheet_render::{CaptureError, CaptureOptions, Images, lay_out_in};

use crate::render::{NEAR, SCALE, document, drawn, export, glyphs, images, node, options};
use crate::strict::check;

const XLINK: &str = "http://www.w3.org/1999/xlink";

/// `[a, b, c, d, e, f]`, as SVG writes it.
type Matrix = [f64; 6];

const STILL: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn after(m: Matrix, n: Matrix) -> Matrix {
    [
        m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5],
    ]
}

fn turn(degrees: f64) -> Matrix {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [cos, sin, -sin, cos, 0.0, 0.0]
}

/// `m` about the middle of a box.
fn about([x, y, w, h]: [f64; 4], m: Matrix) -> Matrix {
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    after(after([1.0, 0.0, 0.0, 1.0, cx, cy], m), [1.0, 0.0, 0.0, 1.0, -cx, -cy])
}

fn point(m: Matrix, [x, y]: [f64; 2]) -> [f64; 2] {
    [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}

fn corners(m: Matrix, [x, y, w, h]: [f64; 4]) -> [[f64; 2]; 4] {
    [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(|p| point(m, p))
}

fn numbers(value: &str) -> Vec<f64> {
    value.split([' ', ',', '(', ')']).filter_map(|v| v.parse().ok()).collect()
}

fn number(node: &Node, name: &str) -> f64 {
    node.attribute(name).unwrap_or("0").parse().unwrap_or_else(|_| panic!("{name} of {node:?}"))
}

fn matrix(value: &str) -> Matrix {
    match (value.split('(').next(), numbers(value).as_slice()) {
        (Some("translate"), &[x, y]) => [1.0, 0.0, 0.0, 1.0, x, y],
        (Some("matrix"), &[a, b, c, d, e, f]) => [a, b, c, d, e, f],
        _ => panic!("transform {value}"),
    }
}

/// Everything between the file and what is inside `node`.
fn seen(node: Node) -> Matrix {
    let mut all: Vec<Matrix> = node.ancestors().filter_map(|n| n.attribute("transform")).map(matrix).collect();
    all.reverse();
    all.into_iter().fold(STILL, after)
}

fn rect(node: &Node) -> [f64; 4] {
    ["x", "y", "width", "height"].map(|name| number(node, name))
}

/// The rectangle filled with `color`.
fn filled<'a>(doc: &'a Document, color: &str) -> Node<'a, 'a> {
    doc.descendants().find(|n| n.has_tag_name("rect") && n.attribute("fill") == Some(color)).unwrap_or_else(|| panic!("nothing is {color}"))
}

fn assert_near(a: [[f64; 2]; 4], b: [[f64; 2]; 4], most: f64) {
    let off = a.iter().flatten().zip(b.iter().flatten()).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    assert!(off <= most, "{off} off: {a:?} {b:?}");
}

fn page(doc: &Arc<Design>) -> VectorExport {
    let out = svg_with(doc.clone(), &options(None), &SvgOptions::default()).expect("export");
    check(&out.svg);
    out
}

fn picked(doc: &Arc<Design>, names: &[&str]) -> VectorExport {
    let ids: Vec<String> = names.iter().map(|name| node(doc, name)).collect();
    let out = export(doc, &ids.iter().map(String::as_str).collect::<Vec<_>>(), false);
    check(&out.svg);
    out
}

// Places.

/// The place of the box called `name` before any transform.
fn placed(doc: &Arc<Design>, name: &str) -> [f64; 4] {
    let (_, layout) = lay_out_in(doc, &None, (800.0, doc.page_box().1 as f32), images());
    layout.boxes[layout.by_node[&node(doc, name)]].rect.map(f64::from)
}

const FAR: &str = "<div style='position:absolute;left:0;top:0;width:10px;height:10px;background:#111111'></div>\
    <div data-t='a' style='position:absolute;left:4000px;top:4000px;width:300px;height:200px;background:#222222;transform:rotate(1deg)'>\
    <div data-t='b' style='position:absolute;left:33px;top:20px;width:120px;height:90px;background:#333333;transform:rotate(30deg) scale(.75)'>\
    <div data-t='c' style='position:absolute;left:10px;top:10px;width:40px;height:30px;background:#444444;transform:translate(5.3px,7.1px) rotate(-17deg)'></div></div></div>";

/// Where the corners of the three boxes of [`FAR`] are on the page.
fn far() -> [[[f64; 2]; 4]; 3] {
    let (a, b, c) = ([4000.0, 4000.0, 300.0, 200.0], [4033.0, 4020.0, 120.0, 90.0], [4043.0, 4030.0, 40.0, 30.0]);
    let first = about(a, turn(1.0));
    let second = after(first, about(b, after(turn(30.0), [0.75, 0.0, 0.0, 0.75, 0.0, 0.0])));
    let third = after(second, about(c, after([1.0, 0.0, 0.0, 1.0, 5.3, 7.1], turn(-17.0))));
    [corners(first, a), corners(second, b), corners(third, c)]
}

#[test]
fn nested_transforms_far_from_the_origin_stay_within_a_thousandth_of_a_pixel() {
    let out = page(&document(FAR));
    let doc = Document::parse(&out.svg).expect("XML");
    for (color, want) in ["#222222", "#333333", "#444444"].into_iter().zip(far()) {
        let box_ = filled(&doc, color);
        // Two decimals of a sine would be 20 pixels off out here.
        assert_near(corners(seen(box_), rect(&box_)), want, 1e-3);
    }
}

/// A `transform-origin` in pixels, in shares of the box, and in both, far out and on a large box.
#[test]
fn a_transform_turns_about_the_point_css_names() {
    let [x, y, w, h] = [4001.0, 3003.0, 1777.0, 913.0];
    for (origin, pivot) in [
        ("0 0", [0.0, 0.0]), ("0% 0%", [0.0, 0.0]), ("33.3px 71.9px", [33.3, 71.9]), ("-120px 4000px", [-120.0, 4000.0]), ("33.3% 12.5%", [0.333 * w, 0.125 * h]),
        ("right 20px bottom 10px", [w / 2.0, h / 2.0]), ("calc(100% - 20px) calc(25% + 8px)", [w - 20.0, 0.25 * h + 8.0]), ("right top", [w, 0.0]), ("center", [w / 2.0, h / 2.0]),
    ] {
        let doc = document(&format!("<div data-t='box' style='position:absolute;left:{x}px;top:{y}px;width:{w}px;height:{h}px;background:#f0c020;transform:rotate(17deg) scale(1.3);transform-origin:{origin}'></div>\
            <div style='position:absolute;left:0;top:0;width:10px;height:10px;background:#000'></div>"));
        let out = page(&doc);
        let parsed = Document::parse(&out.svg).expect("XML");
        let shape = filled(&parsed, "#f0c020");
        let ground = rect(&filled(&parsed, "#000000"));
        let turned = after(turn(17.0), [1.3, 0.0, 0.0, 1.3, 0.0, 0.0]);
        let (px, py) = (x + pivot[0], y + pivot[1]);
        let want = after(after([1.0, 0.0, 0.0, 1.0, px, py], turned), [1.0, 0.0, 0.0, 1.0, -px, -py]);
        let want = corners(want, [x, y, w, h]).map(|[a, b]| [a + ground[0], b + ground[1]]);
        assert_near(corners(seen(shape), rect(&shape)), want, 1e-3);
    }
}

#[test]
fn a_layer_on_its_own_keeps_the_transforms_clip_and_opacity_around_it() {
    let html = FAR.replace("background:#222222", "background:#222222;overflow:hidden;opacity:.5;border-radius:12px");
    let doc = document(&html);
    let out = picked(&doc, &["c"]);
    let parsed = Document::parse(&out.svg).expect("XML");
    assert!(!out.svg.contains("#222222") && !out.svg.contains("#333333"), "only the layer itself is drawn: {}", out.svg);
    let layer = filled(&parsed, "#444444");
    let got = corners(seen(layer), rect(&layer));
    let [_, _, want] = far();
    // The file starts at the top left of what the layer covers.
    let start = [0, 1].map(|k| want.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min));
    assert_near(got, want.map(|[x, y]| [x - start[0], y - start[1]]), 1e-3);
    let end = [0, 1].map(|k| want.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max));
    assert!((f64::from(out.width) - (end[0] - start[0])).abs() < 1e-3 && (f64::from(out.height) - (end[1] - start[1])).abs() < 1e-3);
    assert!(layer.ancestors().any(|n| n.attribute("opacity") == Some("0.5")));
    let clip = layer.ancestors().find_map(|n| n.attribute("clip-path")).expect("the clip around it");
    let id = clip.trim_start_matches("url(#").trim_end_matches(')');
    let shape = parsed.descendants().find(|n| n.attribute("id") == Some(id)).and_then(|n| n.first_element_child()).expect("a shape");
    assert_eq!((shape.attribute("width"), shape.attribute("height"), shape.attribute("rx")), (Some("300"), Some("200"), Some("12")));
}

/// The layout puts boxes on whole pixels, as the canvas shows them. What is on or around a box, and
/// where a transform moves it, has fractions.
#[test]
fn fractions_of_a_pixel_stay_as_they_are_written() {
    let doc = document("<div style='position:absolute;left:0;top:0;width:100px;height:100px;background:#111111'>\
        <div style='position:absolute;left:10px;top:20px;width:33px;height:27px;background:#222222;border-radius:5.55px;transform:translate(.123px,-.456px)'></div>\
        <div style='position:absolute;left:50px;top:20px;width:33px;height:27px;outline:1.25px solid #333333;outline-offset:2.375px'></div></div>");
    let out = page(&doc);
    assert!(out.svg.contains(r#"transform="translate(0.123 -0.456)""#), "{}", out.svg);
    assert!(out.svg.contains(r#"x="10" y="20" width="33" height="27" rx="5.55""#), "{}", out.svg);
    // Around the middle of the line: half of it past the offset.
    assert!(out.svg.contains(r#"x="47" y="17" width="39" height="33""#) && out.svg.contains(r#"stroke-width="1.25""#), "{}", out.svg);
}

#[test]
fn a_selection_is_as_large_as_everything_it_draws() {
    let doc = document("<div data-t='a' style='position:absolute;left:100px;top:100px;width:50px;height:50px;background:#111111;box-shadow:4px 6px 10px 2px #000'></div>\
        <div data-t='b' style='position:absolute;left:300px;top:100px;width:50px;height:50px;background:#222222;outline:3px solid #000;outline-offset:4px'></div>\
        <div data-t='c' style='position:absolute;left:100px;top:300px;width:0;height:0'><div style='position:absolute;left:10px;top:5px;width:30px;height:20px;background:#333333'></div></div>\
        <div data-t='d' style='position:absolute;left:300px;top:300px;width:50px;height:50px;overflow:hidden'><div style='position:absolute;left:10px;top:5px;width:300px;height:20px;background:#444444'></div></div>");
    let size = |name: &str| { let out = picked(&doc, &[name]); (out.width, out.height) };
    // Three deviations of the blur, and the spread, past the box on each side, moved by the offset.
    assert_eq!(size("a"), (50.0 + 2.0 * 17.0, 50.0 + 2.0 * 17.0));
    assert_eq!(size("b"), (50.0 + 2.0 * 7.0, 50.0 + 2.0 * 7.0));
    assert_eq!(size("c"), (30.0, 20.0), "a layer without a size shows what is in it");
    assert_eq!(size("d"), (50.0, 50.0), "what is cut off doesn't count");
    let both = picked(&doc, &["b", "c"]);
    assert_eq!((both.width, both.height), (357.0 - 110.0, 325.0 - 93.0));
}

/// The left, top, right and bottom edge of all that a file draws, from its own corner: seen on a sheet
/// with room on every side, so that what the file cuts off counts as well.
fn covered(out: &VectorExport) -> [f64; 4] {
    const ROOM: f32 = 120.0;
    let size = |[x, y, w, h]: [f32; 4]| format!(r#"width="{w}" height="{h}" viewBox="{x} {y} {w} {h}""#);
    let own = size([0.0, 0.0, out.width, out.height]);
    assert!(out.svg.contains(&own), "no {own} in {}", out.svg);
    let roomy = size([-ROOM, -ROOM, out.width + 2.0 * ROOM, out.height + 2.0 * ROOM]);
    let [_, sheet] = drawn(&out.svg.replacen(&own, &roomy, 1));
    let inked = (0..sheet.height).flat_map(|y| (0..sheet.width).map(move |x| (x, y))).filter(|&(x, y)| sheet.at(x, y).iter().any(|c| *c < 255 - NEAR));
    let edges = inked.map(|(x, y)| [x, y, x + 1, y + 1]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
    edges.expect("ink").map(|at| f64::from(at) / f64::from(SCALE) - f64::from(ROOM))
}

/// A line that `vector-effect` keeps as wide is as wide in the size of the file too, whether its view
/// is smaller or larger than its box, and whoever says so.
#[test]
fn a_selection_holds_lines_that_stay_as_wide() {
    const STEADY: &str = "vector-effect='non-scaling-stroke'";
    let square = |line: &str| format!("<rect x='0' y='25' width='50' height='50' fill='none' stroke='red' {line}/>");
    let large = "viewBox='0 0 100 100' width='20' height='20'";
    // The attributes of the SVG and what is in it, and how far that goes past its left, top, right
    // and bottom edge.
    let cases = [
        (large, square(&format!("stroke-width='10' {STEADY}")), [5.0, 0.0, 0.0, 0.0]),
        (large, square("stroke-width='10'"), [1.0, 0.0, 0.0, 0.0]),
        // The width is inherited, and what keeps it isn't.
        (large, format!("<g stroke-width='10'><g>{}</g></g>", square(STEADY)), [5.0, 0.0, 0.0, 0.0]),
        (large, format!("<g {STEADY}>{}</g>", square("stroke-width='10'")), [1.0, 0.0, 0.0, 0.0]),
        ("viewBox='0 0 100 100' width='20' height='20' stroke-width='10'", square(STEADY), [5.0, 0.0, 0.0, 0.0]),
        // CSS says it as well, over the attribute.
        (large, square("style='vector-effect:non-scaling-stroke;stroke-width:10px'"), [5.0, 0.0, 0.0, 0.0]),
        (large, format!("<style>.steady{{vector-effect:non-scaling-stroke}}</style>{}", square("class='steady' stroke-width='10'")), [5.0, 0.0, 0.0, 0.0]),
        (large, square(&format!("stroke-width='10' {STEADY} style='vector-effect:none'")), [1.0, 0.0, 0.0, 0.0]),
        // A view that is ten times smaller than its box.
        ("viewBox='0 0 10 10' width='100' height='100'", format!("<rect x='0' y='3' width='4' height='4' fill='none' stroke='red' stroke-width='10' {STEADY}/>"), [5.0, 0.0, 0.0, 0.0]),
        // Not the same in both directions.
        ("viewBox='0 0 20 10' preserveAspectRatio='none' width='40' height='80'", format!("<rect x='0' y='0' width='10' height='5' fill='none' stroke='red' stroke-width='8' {STEADY}/>"), [4.0, 4.0, 0.0, 0.0]),
        // In a group that moves it, and with the pointed tip of a corner, a line's width long.
        (large, format!("<g transform='translate(-10 0) rotate(90 25 50)'>{}</g>", square(&format!("stroke-width='10' {STEADY}"))), [7.0, 0.0, 0.0, 0.0]),
        (large, format!("<path d='M20 40L0 50L20 60' fill='none' stroke='red' stroke-width='4' {STEADY}/>"), [2.0 * 5.0_f64.sqrt(), 0.0, 0.0, 0.0]),
        (large, format!("<path d='M0 50L20 40V60L0 50Z' fill='none' stroke='red' stroke-width='4' {STEADY}/>"), [2.0 * 5.0_f64.sqrt(), 0.0, 0.0, 0.0]),
        (large, format!("<path d='M20 40L0 50L20 60' fill='none' stroke='red' stroke-width='4' {STEADY} style='stroke-linejoin:round'/>"), [2.0, 0.0, 0.0, 0.0]),
        (large, format!("<path d='M20 47L0 50L20 53' fill='none' stroke='red' stroke-width='4' stroke-miterlimit='9' {STEADY}/>"), [2.0 * 409.0_f64.sqrt() / 3.0, 0.0, 0.0, 0.0]),
        (large, format!("<path d='M0 40L20 60' stroke='red' stroke-width='10' stroke-linecap='square' {STEADY}/>"), [50.0_f64.sqrt(), 0.0, 0.0, 0.0]),
        (large, format!("<g transform='rotate(180)' transform-origin='10 50'>{}</g>", square(&format!("stroke-width='10' {STEADY}"))), [11.0, 0.0, 0.0, 0.0]),
        ("viewBox='0 0 1 1' width='100' height='100'", format!("<circle cx='.5' cy='.2' r='.2' fill='none' stroke='red' stroke-width='6' {STEADY}/>"), [0.0, 3.0, 0.0, 0.0]),
        // Where no file can say so, a line that only CSS keeps as wide is as wide as its view makes it.
        ("viewBox='0 0 10 20' preserveAspectRatio='none' width='100' height='100'", "<path d='M0 10a5 4 30 0 1 5 0' fill='none' stroke='red' stroke-width='2' style='vector-effect:non-scaling-stroke'/>".into(), [5.492, 0.0, 0.0, 0.0]),
        ("viewBox='0 0 10 20' preserveAspectRatio='none' width='100' height='100'", "<path d='M0 10a5 4 30 0 1 5 0' fill='none' stroke='red' stroke-width='2' stroke-linecap='round' style='vector-effect:non-scaling-stroke'/>".into(), [10.0, 0.0, 0.0, 0.0]),
        // Percentage-sized shapes resolve against the SVG viewport before measuring stroke reach.
        (large, format!("<rect y='25' width='100%' height='50' fill='none' stroke='red' stroke-width='10' {STEADY}/>"), [5.0, 0.0, 5.0, 0.0]),
        (large, format!("<circle cx='50%' cy='50%' r='50%' fill='none' stroke='red' stroke-width='10' {STEADY}/>"), [5.0, 5.0, 5.0, 5.0]),
        // Butt caps expand only perpendicular to the stroke; round and square caps also extend past endpoints.
        (large, format!("<path d='M0 50H100' fill='none' stroke='red' stroke-width='10' {STEADY}/>"), [0.0; 4]),
        (large, format!("<path d='M0 40L20 60' fill='none' stroke='red' stroke-width='10' {STEADY}/>"), [12.5_f64.sqrt(), 0.0, 0.0, 0.0]),
        (large, format!("<path d='M0 50H100' fill='none' stroke='red' stroke-width='10' stroke-linecap='round' {STEADY}/>"), [5.0, 0.0, 5.0, 0.0]),
        (large, format!("<path d='M0 50H100' fill='none' stroke='red' stroke-width='10' stroke-linecap='square' {STEADY}/>"), [5.0, 0.0, 5.0, 0.0]),
        // Round joins bound only their outer join arc, not a full disk past a nearby butt cap.
        (large, format!("<path d='M0 50H10L50 55' fill='none' stroke='red' stroke-width='10' stroke-linejoin='round' {STEADY}/>"), [0.0; 4]),
        // Dashed strokes split into painted runs before bounding caps and joins (including % dashes).
        ("viewBox='0 0 100 100' width='100' height='100'", "<path d='M30 10L0 50L30 90' fill='none' stroke='red' stroke-width='20' stroke-linejoin='bevel' stroke-linecap='round' stroke-dasharray='49 60'/>".into(), [9.4, 0.0, 0.0, 0.0]),
        ("viewBox='0 0 100 100' width='100' height='100'", "<path d='M30 10L0 50L30 90' fill='none' stroke='red' stroke-width='20' stroke-linejoin='bevel' stroke-linecap='square' stroke-dasharray='49 60'/>".into(), [13.4, 4.0, 0.0, 0.0]),
        ("viewBox='0 0 100 100' width='100' height='100'", "<path d='M30 10L0 50L30 90' fill='none' stroke='red' stroke-width='20' stroke-linejoin='bevel' stroke-linecap='round' stroke-dasharray='49% 60%'/>".into(), [9.4, 0.0, 0.0, 0.0]),
        ("viewBox='0 0 100 100' width='100' height='100'", "<path d='M30 10L0 50L30 90' fill='none' stroke='red' stroke-width='20' stroke-linejoin='bevel' stroke-linecap='square' stroke-dasharray='49% 60%'/>".into(), [13.4, 4.0, 0.0, 0.0]),
        // Dashes in units of `pathLength` leave the corner out, also of a line that stays as wide.
        ("viewBox='0 0 100 100' width='100' height='100'", "<path d='M30 10L0 50L30 90' fill='none' stroke='red' stroke-width='8' pathLength='10' stroke-dasharray='4 2'/>".into(), [0.0; 4]),
        ("viewBox='0 0 100 100' width='100' height='100'", format!("<path d='M30 10L0 50L30 90' fill='none' stroke='red' stroke-width='8' pathLength='10' stroke-dasharray='4 2' {STEADY}/>"), [0.0; 4]),
        // A width that is a share of the view, measured along its diagonal, whoever says so.
        ("viewBox='0 0 100 100' width='100' height='100'", "<path d='M0 0H100' stroke='red' stroke-width='20%'/>".into(), [0.0, 10.0, 0.0, 0.0]),
        ("viewBox='0 0 20 140' width='20' height='140'", "<path d='M0 0H20' stroke='red' stroke-width='10%'/>".into(), [0.0, 5.0, 0.0, 0.0]),
        ("viewBox='0 0 100 100' width='50' height='50'", "<path d='M0 0H100' stroke='red' stroke-width='20%'/>".into(), [0.0, 5.0, 0.0, 0.0]),
        ("viewBox='0 0 100 100' width='100' height='100' stroke-width='20%'", "<g><path d='M0 0H100' stroke='red'/></g>".into(), [0.0, 10.0, 0.0, 0.0]),
        ("viewBox='0 0 100 100' width='100' height='100' stroke-width='0'", "<path d='M0 0H100' stroke='red' stroke-width='20%'/>".into(), [0.0, 10.0, 0.0, 0.0]),
        ("viewBox='0 0 100 100' width='100' height='100'", "<g stroke-width='20%'><path d='M0 0H100' stroke='red' stroke-width=' 4px '/></g>".into(), [0.0, 2.0, 0.0, 0.0]),
        ("viewBox='0 0 100 100' width='100' height='100' stroke-width='20%'", "<path d='M0 0H100' stroke='red' stroke-width='0'/><rect width='9' height='9'/>".into(), [0.0; 4]),
        // What a `<use>` draws comes as a picture of the box.
        (large, format!("<defs><rect id='r' y='25' width='50' height='50' fill='none' stroke='red' {STEADY}/></defs><use href='#r' stroke-width='10'/>"), [0.0; 4]),
    ];
    let mut wrong = Vec::new();
    for (attributes, inside, past) in cases {
        let doc = document(&format!("<svg data-t='s' {attributes} style='position:absolute;left:100px;top:100px'>{inside}</svg>"));
        let out = picked(&doc, &["s"]);
        let [_, _, w, h] = placed(&doc, "s");
        // The box, and a whole pixel for each that a line begins.
        let whole = past.map(|by| if by < 1e-3 { 0.0 } else { (by - 1e-3).ceil() });
        let size = [f64::from(out.width), f64::from(out.height)];
        let seen = covered(&out);
        let cut = [-seen[0], -seen[1], seen[2] - size[0], seen[3] - size[1]].into_iter().any(|by| by > 0.0);
        if size != [w + whole[0] + whole[2], h + whole[1] + whole[3]] || cut {
            wrong.push(format!("{attributes} {inside}: {size:?} for a box of {w} by {h} and {past:?} past it, with ink in {seen:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // All of the line of the first one is there: a square that it fills up to its middle.
    let doc = document(&format!("<svg data-t='s' {large} style='position:absolute;left:100px;top:100px'>{}</svg>", square(&format!("stroke-width='10' {STEADY}"))));
    let out = picked(&doc, &["s"]);
    assert_eq!((out.width, out.height), (25.0, 20.0));
    let [plain, _] = drawn(&out.svg);
    for (x, y) in (0..plain.height).flat_map(|y| (0..plain.width).map(move |x| (x, y))) {
        let want = if (x as f32) < 20.0 * SCALE { [255, 0, 0] } else { [255; 3] };
        assert_eq!(plain.at(x, y), want, "{x} {y}");
    }
    // Past the dash enumeration limit, square caps still pad by half * sqrt(2) so diagonal caps fit.
    let many = document(
        "<svg data-t='s' viewBox='0 0 100 100' width='100' height='100' style='position:absolute;left:100px;top:100px'>\
         <path d='M30 10L0 50L30 90H12000' fill='none' stroke='red' stroke-width='20' stroke-linejoin='bevel' stroke-linecap='square' stroke-dasharray='1 1'/></svg>",
    );
    let out = picked(&many, &["s"]);
    assert_eq!(out.width, 12030.0, "expected 15px left + 12000 + 15px right for square-cap dash fallback");
}

/// Only letters that show and the lines through them cast shadows, so nothing else makes room for one.
#[test]
fn a_selection_has_room_for_the_shadows_that_are_there() {
    let layer = |style: &str, words: &str| document(&format!("<p data-t='p' style='position:absolute;left:200px;top:100px;width:110px;margin:0;font:700 40px/60px Inter;{style}'>{words}</p>"));
    let filled = "background:linear-gradient(red,blue);-webkit-background-clip:text;background-clip:text";
    let boxed = |color: &str| format!("<span style='color:{color};background:#f0c020;padding:2px 6px'>Ink</span>");
    let some = |color: &str| format!("<span style='color:{color};{filled}'>Ink</span>");
    let sized = |doc: &Arc<Design>| {
        let out = export(doc, &[&node(doc, "p")], true);
        check(&out.svg);
        out
    };
    let shadow = "text-shadow:100px 0 0 black";
    let mut wrong = Vec::new();
    for (name, style, words, casts) in [
        ("letters", String::new(), "Ink".to_owned(), true),
        ("a gradient in clear letters", format!("color:transparent;{filled}"), "Ink".into(), false),
        ("a gradient in faint letters", format!("color:rgba(0,0,0,.3);{filled}"), "Ink".into(), true),
        ("a line around clear letters", "color:transparent;-webkit-text-stroke:3px #000".into(), "Ink".into(), false),
        ("a wide line around letters", "-webkit-text-stroke:16px #000".into(), "Ink".into(), true),
        ("a box with clear letters", String::new(), boxed("transparent"), false),
        ("a box with letters", String::new(), boxed("#000"), true),
        ("a gradient in some clear letters", String::new(), some("transparent"), false),
        ("a line under clear letters", "color:transparent;text-decoration:underline 4px #c81450".into(), "Ink".into(), true),
        ("a line under a gradient", format!("color:transparent;text-decoration:underline 4px #c81450;{filled}"), "Ink".into(), true),
        ("some letters of clear ones", "color:transparent".into(), "I<b style='color:#000'>n</b>k".into(), true),
        ("clear letters that run down", format!("color:transparent;writing-mode:vertical-rl;width:60px;height:110px;{filled}"), "Ink".into(), false),
        ("letters that run down", "writing-mode:vertical-rl;width:60px;height:110px".into(), "Ink".into(), true),
    ] {
        let bare = sized(&layer(&style, &words));
        let out = sized(&layer(&format!("{style};{shadow}"), &words));
        let (size, before, right) = ((out.width, out.height), (bare.width, bare.height), f64::from(out.width) - covered(&out)[2]);
        // The shadow ends where the file does, give or take the pixel it ends in.
        if if casts { size.0 <= before.0 + 20.0 || !(-0.01..=1.5).contains(&right) } else { size != before } {
            wrong.push(format!("{name}: {size:?}, {before:?} without a shadow, and {right} of it empty on the right"));
        }
    }
    // Nor does a shadow that can't be seen, or one of a field, which draws none.
    let size = |doc: &Arc<Design>| { let out = sized(doc); (out.width, out.height) };
    let plain = size(&layer("", "Ink"));
    for (name, css) in [("a clear shadow", "text-shadow:100px 0 0 transparent"), ("a shadow in the color of clear text", "color:transparent;text-shadow:100px 0 0")] {
        if size(&layer(css, "Ink")) != plain {
            wrong.push(format!("{name}: {:?} and not {plain:?}", size(&layer(css, "Ink"))));
        }
    }
    let field = |css: &str| size(&document(&format!("<input data-t='p' value='Ink' style='position:absolute;left:200px;top:100px;width:110px;height:50px;font:22px Inter;{css}'>")));
    if field(shadow) != field("") {
        wrong.push(format!("a field: {:?} and not {:?}", field(shadow), field("")));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// Selections.

const STACKS: &str = "<div style='position:absolute;left:0;top:0;width:200px;height:200px;z-index:1'>\
      <div data-t='a' style='position:absolute;left:10px;top:10px;width:60px;height:60px;z-index:10;background:#aa0000'></div></div>\
    <div style='position:absolute;left:0;top:0;width:200px;height:200px;z-index:2'>\
      <div data-t='b' style='position:absolute;left:40px;top:40px;width:60px;height:60px;z-index:1;background:#00bb00'>\
        <div data-t='c' style='width:20px;height:20px;background:#0000cc'></div></div></div>";

#[test]
fn layers_of_different_parents_keep_the_order_of_the_page() {
    let doc = document(STACKS);
    for order in [["a", "b"], ["b", "a"]] {
        let out = picked(&doc, &order);
        let (a, b) = (out.svg.find("#aa0000").expect("a"), out.svg.find("#00bb00").expect("b"));
        assert!(a < b, "a z-index only counts inside its parent: {}", out.svg);
        // Where they overlap, the later parent's layer is on top.
        let [plain, _] = drawn(&out.svg);
        assert_eq!(plain.at(2 * 55, 2 * 55), [0, 0xbb, 0]);
    }
}

#[test]
fn a_layer_picked_twice_or_with_its_parent_is_there_once() {
    let doc = document(STACKS);
    let once = picked(&doc, &["b"]).svg;
    assert_eq!(picked(&doc, &["b", "b"]).svg, once);
    assert_eq!(picked(&doc, &["c", "b"]).svg, once);
    assert_eq!(once.matches("#0000cc").count(), 1);
}

/// Two pages: the first and one called "Two", with a layer on each.
fn paged() -> Arc<Design> {
    let json = r##"{"model":"web","schemaVersion":3,"id":"d","name":"Doc","nodes":{
        "one":{"kind":"element","id":"one","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{"data-name":"First"},
            "styles":{"position":"absolute","left":"0","top":"0","width":"20px","height":"20px","background":"#ff0000"}},
        "page":{"kind":"element","id":"page","parentId":null,"order":2,"namespace":"html","tag":"div","attributes":{"data-sheet-page":"Two"},
            "styles":{"width":"300px","height":"200px","overflow":"hidden","background":"#eeeeee"}},
        "two":{"kind":"element","id":"two","parentId":"page","order":1,"namespace":"html","tag":"div","attributes":{"data-name":"Second"},
            "styles":{"width":"20px","height":"20px","background":"#0000ff"}}},
        "roots":["one","page"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},"metadata":{"createdAt":1,"updatedAt":2}}"##;
    Arc::new(Design::parse(json).expect("document"))
}

#[test]
fn layers_of_two_pages_are_refused_and_not_dropped() {
    let doc = paged();
    let with = |roots: &[&str]| svg_with(doc.clone(), &options(None), &SvgOptions { roots, ..SvgOptions::default() });
    let error = with(&["one", "two"]).expect_err("two pages");
    assert!(matches!(&error, CaptureError::MixedPages { .. }));
    let message = error.to_string();
    assert!(message.contains("First") && message.contains("Second") && message.contains("on their own"), "{message}");
    assert!(matches!(with(&["one", "gone"]), Err(CaptureError::MissingNode(id)) if id == "gone"));
    assert!(with(&["two"]).is_ok_and(|out| out.svg.contains("#0000ff")));
    let page = with(&["page", "two"]).expect("a page and a layer on it");
    assert_eq!((page.width, page.height), (300.0, 200.0));
}

#[test]
fn hidden_layers_in_a_selection_are_named_and_a_file_of_nothing_is_an_error() {
    let doc = document("<div data-t='a' style='position:absolute;width:20px;height:20px;background:#111111'></div>\
        <div data-t='b' data-name='Ghost' style='position:absolute;width:20px;height:20px;background:#222222;visibility:hidden'></div>");
    let out = picked(&doc, &["a", "b"]);
    assert_eq!(out.notes, ["\"Ghost\" shows nothing and was left out."]);
    let ghost = node(&doc, "b");
    let alone = svg_with(doc.clone(), &options(None), &SvgOptions { roots: &[&ghost], ..SvgOptions::default() });
    assert!(matches!(alone, Err(CaptureError::NotDrawn(_))));
}

#[test]
fn the_stage_is_there_when_asked_for() {
    let doc = document("<div data-t='a' style='position:absolute;left:0;top:0;width:20px;height:20px;background:#111111'></div>");
    let id = node(&doc, "a");
    let with = |stage: bool| svg_with(doc.clone(), &options(None), &SvgOptions { roots: &[&id], include_stage_background: stage, outline_text: false }).expect("export").svg;
    assert_eq!((with(true).matches("<rect").count(), with(false).matches("<rect").count()), (2, 1));
    let default = SvgOptions::default();
    assert!(default.roots.is_empty() && default.include_stage_background && !default.outline_text);
    assert_eq!(svg(doc.clone(), &options(Some(&id))).expect("export").svg, with(true), "the old way in does what the defaults say");
}

// Gradients.

#[derive(Clone, Copy, Debug)]
struct Stop {
    at: f64,
    /// Straight sRGB and alpha, from 0 to 1.
    color: [f64; 4],
}

fn hex(value: &str) -> [f64; 3] {
    [1, 3, 5].map(|k| f64::from(u8::from_str_radix(&value[k..k + 2], 16).expect("hex")) / 255.0)
}

/// The one linear gradient of a 200×100 box: its stops, and how far along it `x` is.
fn ramp(css: &str) -> (Vec<Stop>, impl Fn(f64) -> f64) {
    let out = page(&document(&format!("<div style='position:absolute;left:0;top:0;width:200px;height:100px;background:{css}'></div>")));
    let doc = Document::parse(&out.svg).expect("XML");
    let gradient = doc.descendants().find(|n| n.has_tag_name("linearGradient")).unwrap_or_else(|| panic!("{}", out.svg));
    let stops = gradient.children().filter(Node::is_element).map(|n| {
        let [r, g, b] = hex(n.attribute("stop-color").expect("color"));
        Stop { at: number(&n, "offset"), color: [r, g, b, n.attribute("stop-opacity").map_or(1.0, |v| v.parse().expect("opacity"))] }
    }).collect();
    let (from, to) = (number(&gradient, "x1"), number(&gradient, "x2"));
    (stops, move |x| (x - from) / (to - from))
}

/// The straight color SVG has at `t`: colors and opacity each on their own way between two stops.
fn mixed(stops: &[Stop], t: f64) -> [f64; 4] {
    let after = stops.partition_point(|stop| stop.at <= t);
    if after == 0 {
        return stops[0].color;
    }
    let Some(next) = stops.get(after) else { return stops[stops.len() - 1].color };
    let last = stops[after - 1];
    let k = (t - last.at) / (next.at - last.at);
    std::array::from_fn(|c| last.color[c] + (next.color[c] - last.color[c]) * k)
}

/// How far a gradient is from `want` anywhere, on black or on white, in 255ths.
fn error(css: &str, want: impl Fn(f64) -> [f64; 4]) -> f64 {
    let (stops, along) = ramp(css);
    apart(&stops, along, want)
}

fn apart(stops: &[Stop], along: impl Fn(f64) -> f64, want: impl Fn(f64) -> [f64; 4]) -> f64 {
    // Never right on a stop, where two of them may meet.
    (0..4000).map(|i| f64::from(i) / 20.0 + 0.013).map(|x| {
        let (got, want) = (mixed(stops, along(x)), want(x / 200.0));
        (0..3).flat_map(|c| [0.0, 1.0].map(|under| {
            let on = |[r, g, b, a]: [f64; 4]| [r, g, b][c] * a + under * (1.0 - a);
            (on(got) - on(want)).abs() * 255.0
        })).fold(0.0, f64::max)
    }).fold(0.0, f64::max)
}

/// CSS mixes two colors with their opacity already in them.
fn premultiplied(a: [f64; 4], b: [f64; 4], k: f64) -> [f64; 4] {
    let alpha = a[3] + (b[3] - a[3]) * k;
    let mix = |c: usize| if alpha > 0.0 { (a[c] * a[3] + (b[c] * b[3] - a[c] * a[3]) * k) / alpha } else { 0.0 };
    [mix(0), mix(1), mix(2), alpha]
}

const RED: [f64; 4] = [200.0 / 255.0, 20.0 / 255.0, 80.0 / 255.0, 1.0];
const BLUE: [f64; 4] = [20.0 / 255.0, 80.0 / 255.0, 200.0 / 255.0, 1.0];

fn faded([r, g, b, _]: [f64; 4], a: f64) -> [f64; 4] {
    [r, g, b, a]
}

#[test]
fn fading_gradients_stay_within_half_a_shade_of_css() {
    let follows = |css: &str, want: &dyn Fn(f64) -> [f64; 4]| {
        let (mut stops, along) = ramp(css);
        for stop in stops.iter_mut().filter(|stop| stop.color[3] > 0.0) {
            // Colors in a file have 8 bits. Other than that each stop has the right one.
            let exact = want(stop.at);
            let off = (0..3).map(|c| (stop.color[c] - exact[c]).abs() * 255.0).fold(0.0, f64::max);
            assert!(off < 0.5 + 1e-3 && (stop.color[3] - exact[3]).abs() < 1e-6, "{css}: {stop:?} is {exact:?}");
            stop.color = exact;
        }
        let off = apart(&stops, along, want);
        assert!(off < 0.5, "{css} is {off} off between its stops");
    };
    for (a, b) in [(1.0, 0.0), (0.0, 1.0), (0.9, 0.1), (0.05, 0.95), (1.0, 0.4), (0.3, 0.3), (0.01, 1.0)] {
        let css = format!("linear-gradient(90deg,rgba(200,20,80,{a}),rgba(20,80,200,{b}))");
        follows(&css, &|t| premultiplied(faded(RED, a), faded(BLUE, b), t));
    }
    follows("linear-gradient(90deg,#c81450,transparent)", &|t| faded(RED, 1.0 - t));
}

#[test]
fn stops_outside_of_the_box_keep_their_slope() {
    for (from, to) in [(-0.5, 1.5), (-0.4, 0.7), (0.2, 3.0), (0.25, 0.75), (-2.0, -1.0)] {
        let css = format!("linear-gradient(90deg,#c81450 {}%,#1450c8 {}%)", from * 100.0, to * 100.0);
        let off = error(&css, |t| premultiplied(RED, BLUE, ((t - from) / (to - from)).clamp(0.0, 1.0)));
        assert!(off < 0.02, "{css} is {off} off");
    }
}

#[test]
fn a_color_hint_bends_the_way_between_two_stops() {
    for hint in [0.2f64, 0.5, 0.8] {
        let off = error(&format!("linear-gradient(90deg,#c81450,{}%,#1450c8)", hint * 100.0), |t| premultiplied(RED, BLUE, t.powf(0.5f64.ln() / hint.ln())));
        assert!(off < 1.0, "a hint at {hint} is {off} off");
    }
}

#[test]
fn every_stop_of_a_long_gradient_is_there() {
    let color = |i: usize| [(i * 53 % 256) as f64, (i * 97 % 256) as f64, (i * 151 % 256) as f64];
    let list: Vec<String> = (0..40).map(|i| { let [r, g, b] = color(i); format!("rgb({r},{g},{b})") }).collect();
    let off = error(&format!("linear-gradient(90deg,{})", list.join(",")), |t| {
        let at = t * 39.0;
        let k = (at.floor() as usize).min(38);
        let whole = |i: usize| { let [r, g, b] = color(i); [r / 255.0, g / 255.0, b / 255.0, 1.0] };
        premultiplied(whole(k), whole(k + 1), at - k as f64)
    });
    assert!(off < 0.02, "{off} off");
}

/// Oklab from sRGB and back, from the definition.
mod oklab {
    pub fn from([r, g, b, a]: [f64; 4]) -> [f64; 4] {
        let [r, g, b] = [r, g, b].map(|c| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055f64).powf(2.4) });
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        [0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s, 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s, 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s, a]
    }

    pub fn to([l, a, b, alpha]: [f64; 4]) -> [f64; 4] {
        let x = (l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
        let y = (l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
        let z = (l - 0.0894841775 * a - 1.2914855480 * b).powi(3);
        let [r, g, b] = [4.0767416621 * x - 3.3077115913 * y + 0.2309699292 * z, -1.2684380046 * x + 2.6097574011 * y - 0.3413193965 * z, -0.0041960863 * x - 0.7034186147 * y + 1.7076147010 * z]
            .map(|c| if c <= 0.0031308 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }.clamp(0.0, 1.0));
        [r, g, b, alpha]
    }
}

#[test]
fn gradients_in_oklab_and_oklch_follow_their_curves() {
    let (from, to) = (oklab::from(RED), oklab::from(BLUE));
    let off = error("linear-gradient(90deg in oklab,#c81450,#1450c8)", |t| oklab::to(std::array::from_fn(|c| from[c] + (to[c] - from[c]) * t)));
    assert!(off < 1.0, "oklab is {off} off");
    let polar = |[l, a, b, _]: [f64; 4]| [l, a.hypot(b), b.atan2(a)];
    let (a, b) = (polar(from), polar(to));
    // The shorter way around.
    let around = (b[2] - a[2] + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    let off = error("linear-gradient(90deg in oklch,#c81450,#1450c8)", |t| {
        let (l, c, h) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + around * t);
        oklab::to([l, c * h.cos(), c * h.sin(), 1.0])
    });
    assert!(off < 1.5, "oklch is {off} off");
}

// Text.

fn texts<'a>(doc: &'a Document) -> Vec<Node<'a, 'a>> {
    doc.descendants().filter(|n| n.has_tag_name("text")).collect()
}

#[test]
fn an_indent_counts_once_in_either_direction() {
    for (style, first, second) in [("", 20.0 + 24.0, 20.0), ("direction:rtl;", f64::NAN, f64::NAN)] {
        let doc = document(&format!("<div style='position:absolute;left:0;top:0;width:9px;height:9px;background:#fff'></div>\
            <p data-t='p' style='position:absolute;left:20px;top:20px;width:200px;margin:0;font:20px/30px Inter;text-indent:24px;{style}'>Lines of words that go on and wrap</p>"));
        let out = page(&doc);
        let parsed = Document::parse(&out.svg).expect("XML");
        let lines = texts(&parsed);
        assert!(lines.len() >= 2, "{}", out.svg);
        let left = |i: usize| number(&lines[i], "x");
        if style.is_empty() {
            assert!((left(0) - first).abs() < 0.01 && (left(1) - second).abs() < 0.01, "{} {}", left(0), left(1));
        } else {
            // Right to left, lines start at the right edge, less the indent. The outlines say how
            // wide each one is.
            let id = node(&doc, "p");
            let outlined = export(&doc, &[&id], true);
            let [_, picture] = drawn(&outlined.svg);
            let right = |rows: std::ops::Range<u32>| (0..picture.width).rev().find(|&x| rows.clone().any(|y| picture.at(x, y)[0] < 128)).expect("letters");
            let (one, two) = (f64::from(right(0..60)) / 2.0, f64::from(right(60..120)) / 2.0);
            assert!((one - 176.0).abs() < 2.5 && (two - 200.0).abs() < 2.5, "{one} {two}");
            assert!(lines.iter().all(|line| line.attribute("text-anchor") == Some("end") && line.attribute("direction") == Some("rtl")));
        }
    }
}

#[test]
fn an_opaque_span_in_see_through_text_says_so() {
    let out = page(&document("<p style='margin:0;font:20px Inter;color:rgba(20,80,200,.5)'>faint <b style='color:#c81450'>strong</b> <i>slanted</i></p>"));
    let doc = Document::parse(&out.svg).expect("XML");
    let [line] = texts(&doc)[..] else { panic!("{}", out.svg) };
    assert_eq!((line.attribute("fill"), line.attribute("fill-opacity")), (Some("#1450c8"), Some("0.5")));
    let strong = line.children().find(|n| n.text() == Some("strong")).expect("span");
    assert_eq!((strong.attribute("fill"), strong.attribute("fill-opacity")), (Some("#c81450"), Some("1")));
    let slanted = line.children().find(|n| n.text() == Some("slanted")).expect("span");
    assert_eq!((slanted.attribute("fill"), slanted.attribute("fill-opacity")), (None, None), "the rest inherits");
}

#[test]
fn font_names_keep_their_quotes_and_commas() {
    for (css, want) in [
        ("Inter", "Inter"), ("\"Foo Bar\",serif", "'Foo Bar', serif"), ("Foo Bar,sans-serif", "'Foo Bar', sans-serif"),
        ("\"Foo, Bar\",monospace", "'Foo, Bar', monospace"), ("\"O'Neill\",serif", r"'O\'Neill', serif"), ("\"3D\",serif", "'3D', serif"),
    ] {
        let mut doc = (*document("<p data-t='p' style='margin:0'>x</p>")).clone();
        let id = node(&doc, "p");
        let Some(Layer::Element(p)) = doc.nodes.get_mut(&id) else { panic!("p") };
        p.styles.insert("font-family".into(), css.into());
        let out = page(&Arc::new(doc));
        let parsed = Document::parse(&out.svg).expect("XML");
        assert_eq!(texts(&parsed)[0].attribute("font-family"), Some(want), "{css}");
    }
}

#[test]
fn styles_of_letters_all_come_along() {
    let out = page(&document("<p style='margin:0;font:20px Inter;font-feature-settings:\"tnum\";word-spacing:3px;letter-spacing:1px'>one \
        <span style='font-feature-settings:\"ss01\";text-decoration:line-through'>two</span></p>"));
    let doc = Document::parse(&out.svg).expect("XML");
    let line = texts(&doc)[0];
    assert_eq!((line.attribute("word-spacing"), line.attribute("letter-spacing")), (Some("3"), Some("1")));
    assert!(line.attribute("style").is_some_and(|style| style.contains("'tnum'")), "{}", out.svg);
    let two = line.children().find(|n| n.text() == Some("two")).expect("span");
    assert!(two.attribute("style").is_some_and(|style| style.contains("'ss01'")), "{}", out.svg);
    let crossed = two.attribute("text-decoration") == Some("line-through") || doc.descendants().any(|n| n.has_tag_name("rect") && n.attribute("fill") == Some("#000000"));
    assert!(crossed, "{}", out.svg);
}

#[test]
fn outlined_text_has_a_shape_for_each_letter_and_no_text() {
    let doc = document("<p data-t='p' style='margin:0;width:120px;font:600 20px/30px Inter'>Hamburg <b style='color:#c81450'>fjord</b> 12</p>\
        <svg viewBox='0 0 100 40' width='100' height='40' font-family='Inter' font-size='20'><text x='50' y='30' text-anchor='middle' fill='#1450c8'>icon</text></svg>");
    let plain = page(&doc);
    assert!(plain.svg.contains("<text") && plain.svg.contains("Hamburg"));
    let out = svg_with(doc, &options(None), &SvgOptions { outline_text: true, ..SvgOptions::default() }).expect("export");
    check(&out.svg);
    let parsed = Document::parse(&out.svg).expect("XML");
    assert!(texts(&parsed).is_empty() && !out.svg.contains("font-family"), "{}", out.svg);
    assert_eq!(out.notes, [""; 0]);
    // A letter begins one outline at least, and more for each hole and dot.
    let begun = parsed.descendants().filter_map(|n| n.attribute("d")).map(|d| d.matches('M').count()).sum::<usize>();
    assert!(begun >= "Hamburgfjord12icon".len() + "ab gdo do i j".replace(' ', "").len(), "{begun}");
    let inks: BTreeSet<&str> = parsed.descendants().filter(|n| n.has_tag_name("path") || n.has_tag_name("g")).filter_map(|n| n.attribute("fill")).collect();
    assert_eq!(inks, BTreeSet::from(["#000000", "#c81450", "#1450c8"]));
}

/// An inline SVG of 200 by 200 with its text as outlines, inside `around`.
fn lettered(around: &str, attributes: &str, inside: &str) -> VectorExport {
    let doc = document(&format!("<div {around}><svg viewBox='0 0 200 200' width='200' height='200' font-family='Inter' font-size='20' {attributes}>{inside}</svg></div>"));
    let out = svg_with(doc, &options(None), &SvgOptions { outline_text: true, ..SvgOptions::default() }).expect("export");
    check(&out.svg);
    out
}

/// White space in an SVG is one space, or none at an end, but a space that doesn't break is a letter.
#[test]
fn spaces_that_dont_break_stay_in_outlined_text() {
    // Where the last letter starts. Each is the same one, so they are as far apart as their outlines.
    let last = |anchor: &str, words: &str| {
        let out = lettered("", "", &format!("<text x='90' y='30' text-anchor='{anchor}'>{words}</text>"));
        let doc = Document::parse(&out.svg).expect("XML");
        let d = doc.descendants().filter_map(|n| n.attribute("d")).next_back().expect("a letter");
        d[1..].split(' ').next().and_then(|x| x.parse::<f64>().ok()).unwrap_or_else(|| panic!("{d}"))
    };
    let (alone, close) = (last("start", "H"), last("start", "HH"));
    let space = last("start", "H H") - close;
    assert!(space > 2.0, "{space}");
    for (anchor, words, want) in [
        ("start", "H&#160;H", close + space), ("start", "H&#160;&#160;H", close + 2.0 * space), ("start", "H &#160; H", close + 3.0 * space),
        ("start", "&#160;H", alone + space), ("start", "H<tspan>&#160;</tspan>&#160;H", close + 2.0 * space),
        ("end", "H&#160;&#160;", last("end", "H") - 2.0 * space),
        // The others are still one space, and none at an end.
        ("start", " \n\t H \n\t\r H", close + space), ("end", "H \n\t ", last("end", "H")),
    ] {
        let found = last(anchor, words);
        assert!((found - want).abs() < 0.01, "{words:?} {anchor}: {found} and not {want}");
    }
}

/// Text takes some of what places its letters from what is around it.
#[test]
fn text_placed_by_what_is_around_it_stays_text() {
    let text = "<text x='100' y='30'>abc</text>";
    // What is around the SVG, its attributes and what is in it, and what the text that stays says of
    // its direction, if it stays.
    for (around, attributes, inside, kept) in [
        ("", "", text.to_owned(), None),
        ("", "direction='rtl'", text.to_owned(), Some("rtl")),
        ("", "", format!("<g direction='rtl'><g>{text}</g></g>"), Some("rtl")),
        ("", "", "<text x='100' y='30' direction='rtl'>abc</text>".to_owned(), Some("rtl")),
        ("", "", "<text x='100' y='30'><tspan direction='rtl'>abc</tspan></text>".to_owned(), Some("ltr")),
        ("", "style='direction:rtl'", text.to_owned(), Some("rtl")),
        ("dir='rtl'", "", text.to_owned(), Some("rtl")),
        ("dir='rtl'", "", "<text x='100' y='30' direction='inherit'>abc</text>".to_owned(), Some("rtl")),
        ("style='direction:rtl'", "", format!("<g>{text}</g>"), Some("rtl")),
        // The closest one counts.
        ("dir='rtl'", "direction='ltr'", text.to_owned(), None),
        ("", "direction='rtl'", format!("<g direction='ltr'>{text}</g>"), None),
        ("", "", format!("<g word-spacing='9'>{text}</g>"), Some("ltr")),
        ("", "", "<g word-spacing='9'><text x='100' y='30' word-spacing='0'>abc</text></g>".to_owned(), None),
        ("style='word-spacing:12px'", "", text.to_owned(), Some("ltr")),
        ("", "writing-mode='tb'", text.to_owned(), Some("ltr")),
        ("", "", format!("<g style='writing-mode:vertical-rl'>{text}</g>"), Some("ltr")),
        ("style='writing-mode:vertical-rl'", "", text.to_owned(), Some("ltr")),
        ("", "", format!("<g dominant-baseline='middle'>{text}</g>"), Some("ltr")),
    ] {
        let out = lettered(around, attributes, &inside);
        let doc = Document::parse(&out.svg).expect("XML");
        let found = texts(&doc);
        assert_eq!(found.len(), usize::from(kept.is_some()), "{around} {attributes} {inside}: {}", out.svg);
        let said = found.first().map(|text| text.ancestors().find_map(|n| n.attribute("direction")).unwrap_or("ltr"));
        assert_eq!(said, kept, "{around} {attributes} {inside}: {}", out.svg);
        if around.contains("word-spacing:12px") {
            assert_eq!(found[0].attribute("word-spacing"), Some("12"), "{}", out.svg);
        }
        if around.contains("writing-mode:vertical-rl") || inside.contains("writing-mode:vertical-rl") {
            assert_eq!(found[0].ancestors().find_map(|n| n.attribute("writing-mode")), Some("tb-rl"), "{}", out.svg);
        }
        assert!(out.notes.len() == found.len() && out.notes.iter().all(|note| note.contains("kept as text")), "{inside}: {:?}", out.notes);
    }
    // `writing-mode: initial` resets an ancestor's vertical mode to `lr-tb`, and `writing-mode: inherit`
    // overrides a stale raw attribute instead of passing it through.
    let reset = lettered("", "", "<g style='writing-mode:vertical-rl'><text x='100' y='30' direction='rtl' style='writing-mode:initial'>abc</text></g>");
    let doc = Document::parse(&reset.svg).expect("XML");
    let text = texts(&doc)[0];
    assert_eq!(text.attribute("writing-mode"), Some("lr-tb"), "{}", reset.svg);
    assert_eq!(text.parent().and_then(|g| g.attribute("writing-mode")), Some("tb-rl"), "{}", reset.svg);
    let inherited = lettered("", "", "<g writing-mode='tb' style='writing-mode:inherit'><text x='100' y='30'>abc</text></g>");
    let doc = Document::parse(&inherited.svg).expect("XML");
    assert!(texts(&doc).is_empty(), "expected outlined text when CSS inherit overrides tb: {}", inherited.svg);
    assert!(!inherited.svg.contains("writing-mode=\"tb\""), "stale writing-mode leaked: {}", inherited.svg);
    // `sideways-lr` runs bottom-to-top, so it must not be mapped to top-to-bottom `tb-rl` or inherit it.
    let sideways = lettered("", "", "<text x='100' y='30' style='writing-mode:sideways-lr'>abc</text>");
    assert!(!sideways.svg.contains("tb-rl"), "sideways-lr must not map to tb-rl: {}", sideways.svg);
    assert!(sideways.notes.iter().any(|note| note.contains("writing-mode")), "expected writing-mode note: {:?}", sideways.notes);
    let nested = lettered("", "", "<g style='writing-mode:vertical-rl'><text x='100' y='30' style='writing-mode:sideways-lr'>abc</text></g>");
    let doc = Document::parse(&nested.svg).expect("XML");
    let text = texts(&doc)[0];
    assert_eq!(text.attribute("writing-mode"), Some("lr-tb"), "sideways-lr must not inherit tb-rl: {}", nested.svg);
    assert!(nested.notes.iter().any(|note| note.contains("writing-mode")), "expected writing-mode note: {:?}", nested.notes);
}

/// A picture has no place in a clip path, so letters that are pictures cut with a mask, which takes
/// how much they cover and not their colors.
#[test]
fn letters_that_are_pictures_cut_by_how_much_they_cover() {
    glyphs();
    let page = |style: &str, words: &str| {
        let doc = document(&format!("<div data-t='root' style='position:absolute;left:0;top:0;width:200px;height:200px'>\
            <p style=\"position:absolute;left:20px;top:20px;margin:0;font:40px/60px 'Sheet Test Glyphs';color:transparent;{style};background-clip:text;-webkit-background-clip:text\">{words}</p></div>"));
        let out = export(&doc, &[&node(&doc, "root")], true);
        check(&out.svg);
        out
    };
    // Each of these cuts something to the letters: tiles, and layers that mix.
    for (name, style) in [
        ("tiles", "background:linear-gradient(#1450c8,#1450c8) 0 0/20px 20px"),
        ("a blend", "background:linear-gradient(#1450c8,#1450c8),linear-gradient(#fff,#fff);background-blend-mode:multiply"),
        ("letters that run down", "writing-mode:vertical-rl;background:linear-gradient(#1450c8,#1450c8) 0 0/20px 20px"),
    ] {
        let out = page(style, "ac");
        let doc = Document::parse(&out.svg).expect("XML");
        let masks: Vec<Node> = doc.descendants().filter(|n| n.has_tag_name("mask")).collect();
        let [mask] = masks[..] else { panic!("{name}: {}", out.svg) };
        assert!(mask.descendants().any(|n| n.has_tag_name("image")) && mask.descendants().any(|n| n.has_tag_name("path")), "{name}: {}", out.svg);
        // The square, one half of the picture, and the other, which is 128/255 there.
        let [_, fine] = drawn(&out.svg);
        let count = |want: [u8; 3]| fine.rgb.iter().filter(|p| p.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 2)).count() as f32 / (SCALE * SCALE);
        let half = [20u32, 80, 200].map(|c| ((c * 128 + 255 * 127) / 255) as u8);
        let (whole, half) = (count([20, 80, 200]), count(half));
        assert!((whole - (32.0 * 32.0 + 20.0 * 40.0)).abs() < 60.0, "{name}: {whole} points of ink\n{}", out.svg);
        assert!((half - 20.0 * 40.0).abs() < 60.0, "{name}: {half} points of half as much\n{}", out.svg);
        // Letters that are only outlines still cut with those.
        let plain = page(style, "aa");
        assert!(plain.svg.contains("<clipPath") && !plain.svg.contains("<mask"), "{name}: {}", plain.svg);
    }
}

/// A letter may be nothing but the layers of color in it, which reach past its own place.
#[test]
fn a_selection_is_as_large_as_letters_made_of_layers() {
    glyphs();
    let doc = document("<p data-t='p' style=\"position:absolute;left:100px;top:100px;width:40px;margin:0;font:40px/40px 'Sheet Test Glyphs'\">b</p>");
    let out = export(&doc, &[&node(&doc, "p")], true);
    check(&out.svg);
    // From 12 points before the letter to 12 after.
    assert_eq!((out.width, out.height), (64.0, 40.0), "{}", out.svg);
    let seen = covered(&out);
    assert_eq!([seen[0], seen[2]], [0.0, 64.0]);
}

// Everything that isn't a vector says so.

#[test]
fn what_is_flattened_or_left_out_is_in_the_notes() {
    let red = "<div style='position:absolute;left:0;top:0;width:60px;height:60px;";
    for (html, note) in [
        (format!("{red}background:conic-gradient(red,blue)'></div>"), Some("conic")),
        (format!("{red}background:conic-gradient(red 0 50%,blue 50%)'></div>"), None),
        (format!("{red}background:linear-gradient(45deg,red,blue) 0 0/7.3px 7.3px'></div>"), Some("pattern")),
        (format!("{red}background:linear-gradient(45deg,red,blue) 0 0/2px 2px'></div>"), Some("pattern")),
        (format!("{red}background:linear-gradient(45deg,red,blue) 0 0/20px 20px'></div>"), None),
        // Bands need no tiles, however small.
        (format!("{red}background:linear-gradient(red,blue) 0 0/7.3px 7.3px'></div>"), None),
        (format!("{red}background:linear-gradient(red,blue),red;background-blend-mode:multiply'></div>"), Some("Blended")),
        (format!("{red}background:red;mix-blend-mode:multiply'></div>"), Some("Blend modes")),
        (format!("{red}background:#fff8;backdrop-filter:blur(4px)'></div>"), Some("Backdrop")),
        (format!("{red}background:linear-gradient(red,#0000);filter:blur(2px) saturate(2);mask-image:linear-gradient(#000,#0000);clip-path:circle(20px);box-shadow:0 0 4px red'></div>"), None),
        ("<svg viewBox='0 0 9 9' width='90' height='90'><defs><pattern id='p' width='3' height='3'><path d='M0 0h1v1z'/></pattern></defs><rect width='9' height='9' fill='url(#p)'/></svg>".into(), Some("patterns")),
        ("<img src='data:image/png;base64,AAAA' style='width:40px;height:40px'>".into(), Some("broken")),
    ] {
        let out = page(&document(&html));
        match note {
            Some(word) => assert!(out.notes.len() == 1 && out.notes[0].contains(word), "{html}: {:?}", out.notes),
            None => assert_eq!(out.notes, [""; 0], "{html}"),
        }
    }
}

/// Tiles are copies of one as long as there are few, counting those that show in part, and one picture
/// past that, however many there would be.
#[test]
fn tiles_are_copies_up_to_a_limit() {
    for (width, height, tiles, copies) in [
        (160, 160, "0 0/10px 10px", Some(256)), (170, 160, "0 0/10px 10px", None), (150, 150, "5px 5px/10px 10px", Some(256)), (160, 160, "5px 5px/10px 10px", None),
        (2560, 10, "0 0/10px 10px", Some(256)), (2570, 10, "0 0/10px 10px", None), (4000, 4000, "0 0/1000px 10px repeat-x", Some(4)), (4000, 4000, "0 0/1px 1px", None),
    ] {
        let out = page(&document(&format!("<div style='position:absolute;left:0;top:0;width:{width}px;height:{height}px;background:linear-gradient(45deg,red,blue) {tiles}'></div>")));
        assert_eq!(out.svg.matches("<use ").count(), copies.unwrap_or(0), "{width} by {height}, {tiles}");
        assert_eq!(out.svg.matches("<image ").count(), usize::from(copies.is_none()), "{width} by {height}, {tiles}");
        assert!(out.notes.len() == usize::from(copies.is_none()) && out.notes.iter().all(|note| note.contains("repeat too often")), "{:?}", out.notes);
    }
}

// Inline SVGs.

/// An inline SVG of 200 by 200, one unit to a point.
fn inline(attributes: &str, inside: &str) -> VectorExport {
    page(&document(&format!("<svg viewBox='0 0 200 200' width='200' height='200' {attributes}>{inside}</svg>")))
}

/// The attributes an element of the file has, less its id.
fn said(node: Node) -> Vec<(String, String)> {
    node.attributes().filter(|a| a.name() != "id").map(|a| (a.name().to_owned(), a.value().to_owned())).collect()
}

/// `clip-path` and the like are attributes of the picture or properties of its box, and the
/// property wins, as anywhere in CSS.
#[test]
fn a_root_clip_is_there_once_whoever_sets_it() {
    let half = "<defs><clipPath id='half'><rect width='100' height='200'/></clipPath></defs><rect width='200' height='200' fill='#1450c8'/>";
    for (attributes, clips, own) in [
        ("clip-path='url(#half)'", 1, true), ("style='clip-path:url(#half)'", 1, true), ("clip-path='url(#half)' style='clip-path:circle(50px)'", 2, false),
        ("clip-path='url(#half)' style='clip-path:none'", 1, false), ("clip-path='url(#gone)'", 1, false),
    ] {
        let out = inline(attributes, half);
        let doc = Document::parse(&out.svg).expect("XML");
        assert_eq!(out.svg.matches("<clipPath").count(), clips, "{attributes}: {}", out.svg);
        let cut: Vec<Node> = doc.descendants().filter(|n| n.has_attribute("clip-path")).collect();
        let within = cut.iter().filter(|n| n.ancestors().skip(1).any(|up| up.has_tag_name("svg") && up.parent_element().is_some())).count();
        assert_eq!((cut.len(), within), (usize::from(own || clips == 2), usize::from(own)), "{attributes}: {}", out.svg);
        assert_eq!(out.notes, [""; 0], "{attributes}");
    }
}

/// CSS writes `mask` as `mask-image`, where `url(#m)` may be a `<mask>` in the picture and not a file.
/// The attribute is for the picture, and what CSS says is for its whole box.
#[test]
fn a_root_mask_is_there_once_whoever_sets_it() {
    let masks = "<mask id='m'><rect width='100' height='200' fill='#fff'/></mask><defs><mask id='n'><rect width='50' height='200' fill='#fff'/></mask></defs><rect id='r' width='200' height='200' fill='#1450c8'/>";
    // Which of them the picture has, and which the mask that the file makes for the box draws, from
    // the last to the first, if it makes one.
    for (attributes, own, whole, notes) in [
        ("mask='url(#m)'", Some("m"), None, 0), ("style='mask:url(#m)'", None, Some(&["m"][..]), 0), ("style='mask-image:url(#n)'", None, Some(&["n"]), 0),
        ("style='-webkit-mask:url(&quot;#m&quot;) no-repeat'", None, Some(&["m"]), 0), ("mask='url(#m)' style='mask:url(#n)'", None, Some(&["n"]), 0),
        ("mask='url(#m)' style='mask:none'", None, None, 0), ("mask='url(#m)' style='mask:linear-gradient(#000,transparent)'", None, Some(&[]), 0),
        ("style='mask:url(#m),url(#n)'", None, Some(&["n", "m"]), 0), ("style='mask:url(#m),linear-gradient(#000,transparent)'", None, Some(&["m"]), 0),
        // What isn't a mask is a picture that isn't there.
        ("style='mask:none,url(#gone),url(#n)'", None, Some(&["n"]), 1), ("style='mask:url(#gone)'", None, Some(&[]), 1), ("style='mask:url(#r)'", None, Some(&[]), 1),
    ] {
        let out = inline(attributes, masks);
        let doc = Document::parse(&out.svg).expect("XML");
        let picture = doc.descendants().find(|n| n.attribute("id") == Some("__sh_s1_r")).and_then(|shape| shape.ancestors().find(|n| n.has_tag_name("svg"))).expect("picture");
        let named = |own: &str| format!("url(#__sh_s1_{own})");
        let within: Vec<Node> = picture.descendants().filter(|n| n.has_attribute("mask")).collect();
        assert_eq!(within.iter().filter_map(|n| n.attribute("mask")).collect::<Vec<_>>(), own.map(named).iter().collect::<Vec<_>>(), "{attributes}: {}", out.svg);
        assert!(within.iter().all(|n| n.has_tag_name("g") && n.parent() == Some(picture)), "{attributes}: {}", out.svg);
        let made: Vec<Node> = doc.descendants().filter(|n| n.has_tag_name("mask") && !n.ancestors().any(|up| up == picture)).collect();
        let boxed = doc.descendants().filter(|n| n.attribute("mask").is_some_and(|mask| mask.starts_with("url(#__sh_mask")));
        assert_eq!((made.len(), boxed.count()), (usize::from(whole.is_some()), usize::from(whole.is_some())), "{attributes}: {}", out.svg);
        if let (Some(whole), [made]) = (whole, &made[..]) {
            assert_eq!(picture.parent_element().and_then(|up| up.attribute("mask")), Some(format!("url(#{})", made.attribute("id").expect("id")).as_str()), "{attributes}: {}", out.svg);
            let drawn: Vec<Node> = made.descendants().filter(|n| n.has_attribute("mask")).collect();
            assert_eq!(drawn.iter().filter_map(|n| n.attribute("mask")).collect::<Vec<_>>(), whole.iter().map(|own| named(own)).collect::<Vec<_>>(), "{attributes}: {}", out.svg);
        }
        assert_eq!(out.notes.len(), notes, "{attributes}: {:?}", out.notes);
    }
}

/// The mask of a box is measured like the picture in it, and covers all of the box, also where the
/// view leaves room beside it.
#[test]
fn a_mask_for_the_box_has_the_view_of_the_picture() {
    // The attributes of an SVG of 200 by 200, and its box in the units of the view.
    for (attributes, whole) in [
        ("viewBox='0 0 200 200'", [0.0, 0.0, 200.0, 200.0]), ("viewBox='0 0 20 10'", [0.0, -5.0, 20.0, 20.0]), ("viewBox='-3 7 10 40' preserveAspectRatio='xMinYMax meet'", [-3.0, 7.0, 40.0, 40.0]),
        ("viewBox='0 0 20 10' preserveAspectRatio='xMaxYMid slice'", [10.0, 0.0, 10.0, 10.0]), ("viewBox='5 5 20 10' preserveAspectRatio='none'", [5.0, 5.0, 20.0, 10.0]), ("", [0.0, 0.0, 200.0, 200.0]),
    ] {
        let out = page(&document(&format!("<div style='position:absolute;left:0;top:0;width:10px;height:10px;background:#111111'></div><svg width='200' height='200' {attributes} style='position:absolute;left:30px;top:50px;mask:url(#m)'><mask id='m'><rect width='9' height='9' fill='#fff'/></mask><rect width='9' height='9'/></svg>")));
        let doc = Document::parse(&out.svg).expect("XML");
        let of = |n: Node| ["x", "y", "width", "height", "viewBox", "preserveAspectRatio"].map(|name| n.attribute(name).map(str::to_owned));
        let views: Vec<Node> = doc.descendants().filter(|n| n.has_tag_name("svg") && n.parent_element().is_some()).collect();
        let [mask, picture] = views[..] else { panic!("{}", out.svg) };
        assert_eq!(of(mask), of(picture), "{attributes}: {}", out.svg);
        assert_eq!(rect(&picture), [30.0, 50.0, 200.0, 200.0]);
        let found = rect(&mask.first_element_child().expect("rect"));
        assert!(found.iter().zip(whole).all(|(a, b)| (a - b).abs() < 1e-5), "{attributes}: {found:?} and not {whole:?}");
    }
}

/// The color and opacity that each shape under `node` has for `paint`, as an SVG 1.1 reader finds
/// them: from the attribute closest to it, going on from a used shape to what uses it.
fn inked(node: Node, paint: &str, mut above: (String, f64), used: bool, out: &mut Vec<(String, f64)>) {
    let doc = node.document();
    let named = |id: &str| doc.descendants().find(|n| n.attribute("id") == Some(id)).expect("what it points at");
    if let Some(own) = node.attribute(paint) {
        own.clone_into(&mut above.0);
    }
    if let Some(own) = node.attribute(format!("{paint}-opacity").as_str()) {
        above.1 = own.parse().expect("number");
    }
    match node.tag_name().name() {
        "rect" | "path" => out.push(match above.0.strip_prefix("url(#").and_then(|v| v.strip_suffix(')')) {
            Some(id) => {
                let stops: Vec<_> = named(id).children().map(|n| (n.attribute("stop-color").expect("color"), n.attribute("stop-opacity").map_or(1.0, |v| v.parse().expect("number")))).collect();
                assert!(stops.len() > 1 && stops.iter().all(|stop| *stop == stops[0]), "one color all over: {stops:?}");
                assert_eq!(named(id).attribute("gradientUnits"), Some("userSpaceOnUse"), "a line has no box to measure in");
                (stops[0].0.to_owned(), stops[0].1 * above.1)
            }
            None => match above.0.strip_prefix("rgba(").and_then(|v| v.strip_suffix(')')).map(numbers).as_deref() {
                Some([r, g, b, a]) => (format!("#{:02x}{:02x}{:02x}", *r as u8, *g as u8, *b as u8), a * above.1),
                _ => above,
            },
        }),
        "use" => {
            let target = node.attribute((XLINK, "href")).and_then(|v| v.strip_prefix('#')).expect("target");
            inked(named(target), paint, above, true, out);
        }
        "svg" | "g" => node.children().filter(Node::is_element).for_each(|child| inked(child, paint, above.clone(), false, out)),
        "symbol" if used => node.children().filter(Node::is_element).for_each(|child| inked(child, paint, above.clone(), false, out)),
        _ => {}
    }
}

/// Any drawing means the same before and after, whatever uses what and wherever its paints are set.
#[test]
fn random_drawings_keep_the_color_and_opacity_of_each_shape() {
    /// Numbers that look random and are the same each time.
    struct Dice(u64);
    impl Dice {
        fn of(&mut self, sides: usize) -> usize {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as usize % sides
        }
        fn pick(&mut self, list: &[&str]) -> String {
            list[self.of(list.len())].to_owned()
        }
    }
    /// An element, which only uses what is complete by then, so that nothing uses itself.
    fn element(dice: &mut Dice, depth: usize, ids: &mut usize, out: &mut String) {
        let says: String = ["fill", "stroke"].map(|paint| {
            let color = dice.pick(&["", "", "", "rgba(255,0,0,0.5)", "rgba(0,0,255,0.4)", "#00ff00", "none"]);
            let opacity = dice.pick(&["", "", "", "0.5", "0.2", "1"]);
            [(String::new(), color), ("-opacity".to_owned(), opacity)].into_iter().filter(|(_, v)| !v.is_empty()).map(|(name, v)| format!(" {paint}{name}='{v}'")).collect::<String>()
        }).concat();
        match dice.of(if depth == 0 { 2 } else { 5 }) {
            0 if *ids > 0 => out.push_str(&format!("<use xlink:href='#p{}'{says}/>", dice.of(*ids))),
            kind @ (3 | 4) => {
                out.push_str(&format!("<{}><g id='NEW'{says}>", if kind == 3 { "defs" } else { "g" }));
                (0..1 + dice.of(3)).for_each(|_| element(dice, depth - 1, ids, out));
                out.push_str(&format!("</g></{}>", if kind == 3 { "defs" } else { "g" }));
                let at = out.rfind("NEW").expect("its place");
                out.replace_range(at..at + 3, &format!("p{ids}"));
                *ids += 1;
            }
            _ => {
                out.push_str(&format!("<rect id='p{ids}' width='9' height='9'{says}/>"));
                *ids += 1;
            }
        }
    }
    let (mut shapes, mut mixed) = (0, 0);
    for seed in 0..600 {
        let (mut dice, mut ids, mut inside) = (Dice(seed), 0, String::new());
        (0..2 + seed % 4).for_each(|_| element(&mut dice, 3, &mut ids, &mut inside));
        let root = dice.pick(&["", "fill='rgba(255,0,0,0.5)'", "stroke='#00ff00' stroke-opacity='0.5'"]);
        let source = format!("<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='{XLINK}' {root}>{inside}</svg>");
        let out = inline(&root, &inside);
        let (before, after) = (Document::parse(&source).expect("XML"), Document::parse(&out.svg).expect("XML"));
        for (paint, first) in [("fill", "#000000"), ("stroke", "none")] {
            let [want, found] = [before.root_element(), after.descendants().filter(|n| n.has_tag_name("svg")).nth(1).expect("the inline SVG")].map(|picture| {
                let mut found = Vec::new();
                inked(picture, paint, (first.to_owned(), 1.0), false, &mut found);
                found
            });
            let same = want.len() == found.len() && want.iter().zip(&found).all(|((color, a), (own, b))| color == own && (color == "none" || (a - b).abs() < 1e-3));
            assert!(same, "{seed} {paint}: {found:?} and not {want:?}\n{source}\n{}", out.svg);
            shapes += want.len();
        }
        mixed += usize::from(out.svg.contains("<linearGradient"));
    }
    assert!(shapes > 2_000 && mixed > 100 && mixed < 500, "{shapes} shapes, and {mixed} drawings with colors apart");
}

/// SVG 1.1 has the alpha of a color and `fill-opacity` as one number, but a used shape may take one
/// of them from the element that uses it, and they multiply.
#[test]
fn a_used_shape_is_as_see_through_as_its_color_times_what_it_inherits() {
    let red = "fill='rgba(255,0,0,.5)'";
    let shape = |own: &str| format!("<defs><rect id='p' width='20' height='20' {own}/></defs>");
    let (r, b) = ("#ff0000", "#0000ff");
    // What is in the SVG, each rectangle it draws, and whether plain numbers can say so.
    for (inside, want, plain) in [
        (format!("{}<use href='#p' fill-opacity='.5'/>", shape(red)), vec![(r, 0.25)], false),
        (format!("{}<use href='#p' fill-opacity='.5'/>", shape("fill='#ff000080'")), vec![(r, 0.25)], false),
        (format!("{}<use href='#p' fill-opacity='.5'/>", shape("style='fill:hsla(0,100%,50%,.5)'")), vec![(r, 0.25)], false),
        (format!("{}<use href='#p' fill-opacity='.5'/><use href='#p'/><use href='#p' style='fill-opacity:20%'/>", shape(red)), vec![(r, 0.25), (r, 0.5), (r, 0.1)], false),
        (format!("{}<g fill-opacity='.5'><use href='#p'/></g>", shape(red)), vec![(r, 0.25)], false),
        (format!("{}<use href='#p' fill-opacity='.5'/>", shape("fill='rgba(255,0,0,.5)' fill-opacity='.4'")), vec![(r, 0.2)], false),
        (format!("{}<defs><g id='q'><use href='#p' fill-opacity='.5'/></g></defs><use href='#q' fill-opacity='.1'/>", shape(red)), vec![(r, 0.25)], false),
        (format!("<defs><g id='p' {red}><rect width='9' height='9'/><rect width='9' height='9' fill='blue'/><rect width='9' height='9' fill-opacity='1'/></g></defs><use href='#p' fill-opacity='.5'/>"),
            vec![(r, 0.25), (b, 0.5), (r, 0.5)], false),
        (format!("<symbol id='p'><rect width='9' height='9' {red}/></symbol><use href='#p' fill-opacity='.5'/>"), vec![(r, 0.25)], false),
        // The color of the element that uses it, which may not reach the shape.
        (format!("{}<use href='#p' fill='rgba(0,0,255,.5)' fill-opacity='.5'/>", shape("fill='red'")), vec![(r, 0.5)], false),
        (format!("{}<use href='#p' fill='rgba(0,0,255,.5)'/>", shape("fill-opacity='.5'")), vec![(b, 0.25)], false),
        // In its own place too, where what is around it is another color.
        (format!("<g fill='rgba(0,0,255,.5)'><rect id='p' width='9' height='9' fill-opacity='.5'/></g><use href='#p' fill='red'/>"), vec![(b, 0.25), (r, 0.5)], false),
        (format!("<g style='color:rgba(255,0,0,.5)' fill='currentColor'>{}<use href='#p' fill-opacity='.5'/></g>", shape("fill='currentColor'")), vec![(r, 0.25)], false),
        // Nothing here says how see-through a fill is but its color, so nothing has to be apart.
        (format!("{}<use href='#p'/>", shape(red)), vec![(r, 0.5)], true),
        (format!("{}<use href='#p' fill='rgba(0,0,255,.5)'/><use href='#p' fill-opacity='1'/>", shape("fill='red'")), vec![(r, 1.0), (r, 1.0)], true),
        (format!("{}<use href='#p' fill='rgba(0,0,255,.5)'/><use href='#p' fill='#0000ff80'/>", shape("")), vec![(b, 0.5), (b, 128.0 / 255.0)], true),
        (format!("{}<use href='#p' fill-opacity='.5'/>", shape("fill='red'")), vec![(r, 0.5)], true),
        // Where nothing is used, each number is known.
        (format!("{}<use href='#p'/><g fill-opacity='.5'><rect width='9' height='9' {red}/></g>", shape(red)), vec![(r, 0.5), (r, 0.25)], true),
    ] {
        for paint in ["fill", "stroke"] {
            let inside = inside.replace("fill", paint);
            let out = inline("", &inside);
            let doc = Document::parse(&out.svg).expect("XML");
            let mut found = Vec::new();
            let picture = doc.descendants().filter(|n| n.has_tag_name("svg")).nth(1).expect("the inline SVG");
            inked(picture, paint, ("#000000".to_owned(), 1.0), false, &mut found);
            let same = found.len() == want.len() && found.iter().zip(&want).all(|((color, a), (want, b))| color == want && (a - b).abs() < 1e-3);
            assert!(same, "{inside}: {found:?} and not {want:?}\n{}", out.svg);
            assert_eq!(!out.svg.contains("<linearGradient"), plain, "{inside}: {}", out.svg);
            assert_eq!(out.notes, [""; 0], "{inside}");
        }
    }
    // An SVG that ends up as a picture leaves nothing behind.
    let out = inline("", &format!("{}<use href='#p' fill-opacity='.5'/><hatch id='h'/>", shape(red)));
    assert!(out.svg.contains("<image") && !out.svg.contains("<defs"), "{}", out.svg);
}

#[test]
fn what_a_used_shape_says_about_its_paint_is_always_written() {
    let out = inline("", "<defs><rect id='p' width='20' height='20' fill='black' stroke='none' fill-opacity='1' stroke-opacity='1' opacity='1' visibility='visible'/><rect id='q' width='9' height='9'/></defs>\
        <rect width='7' height='7' fill='black'/><use href='#p' fill='red'/><use href='#q' fill='red'/>");
    let doc = Document::parse(&out.svg).expect("XML");
    let sized = |width: &str| said(doc.descendants().find(|n| n.has_tag_name("rect") && n.attribute("width") == Some(width)).expect("rectangle"));
    let has = |all: &[(String, String)], name: &str, value: &str| all.iter().any(|(n, v)| n == name && v == value);
    let used = sized("20");
    for (name, value) in [("fill", "#000000"), ("stroke", "none"), ("fill-opacity", "1"), ("stroke-opacity", "1"), ("opacity", "1"), ("visibility", "visible")] {
        assert!(has(&used, name, value), "{name}: {used:?}");
    }
    assert_eq!(sized("9").len(), 2, "what it doesn't say comes from the element that uses it");
    assert_eq!(sized("7").len(), 2, "nothing uses this one, and black is what it inherits");
}

/// Names of SVG 2, HTML, CSS and drawing programs, each on elements of every kind.
#[test]
fn no_other_attribute_gets_out() {
    for name in ["accesskey", "aria-label", "autofocus", "buffered", "class", "contenteditable", "crossorigin", "cursor", "data-name", "decoding", "dir", "draggable",
        "enable-background", "fetchpriority", "focusable", "font-variant", "glyph-name", "href", "hreflang", "inert", "inkscape:label", "is", "isolation", "lang", "layer-name",
        "line-height", "marker", "marker-end", "media", "mix-blend-mode", "nonce", "overflow-x", "p-id", "part", "ping", "playbackorder", "pointer-events", "referrerpolicy", "refX", "rel",
        "role", "shape-padding", "sketch:type", "slot", "spellcheck", "tabindex", "target", "timelinebegin", "title", "transform-box", "translate", "version", "viewbox", "will-change",
        "xlink:actuate", "xlink:show", "xlink:title", "xlink:type", "xml:base", "xml:lang", "xmlns:sketch", "zoomAndPan", "z-index"] {
        let own = format!("{name}='none'");
        let link = if name == "href" { "" } else { own.as_str() };
        let out = inline(link, &format!("<defs {own}><linearGradient {link} id='g'><stop {own} stop-color='red'/></linearGradient></defs><g {own}><rect {own} width='9' height='9' fill='url(#g)'/><text {own}>a</text></g>"));
        assert!(!out.svg.contains("<image") && out.svg.contains(r#"height="9""#), "{name}: {}", out.svg);
        assert_eq!(out.notes, [""; 0], "{name}");
    }
}

/// What SVG 1.1 has no attribute for goes out as shapes that look the same, or as a picture that the
/// notes name, and never as it is.
#[test]
fn nothing_newer_than_svg_1_1_gets_out() {
    let line = "d='M10 10H90V90z' fill='#f0c020' stroke='#1450c8' stroke-width='6'";
    // What is in the SVG, whether it goes out as vectors, and what the notes say.
    for (inside, vectors, note) in [
        (format!("<path {line} vector-effect='non-scaling-stroke'/>"), true, None),
        (format!("<path {line} style='vector-effect:non-scaling-stroke;paint-order:stroke'/>"), true, None),
        (format!("<g transform='scale(1 2)'><path {line} vector-effect='non-scaling-stroke'/></g>"), true, None),
        (format!("<path {line} vector-effect='none' paint-order='normal'/>"), true, None),
        (format!("<path {line} vector-effect='fixed-position'/>"), false, Some("vector-effect")),
        (format!("<g transform='skewX(20)'><path {line} vector-effect='non-scaling-stroke'/></g>"), false, Some("vector-effect")),
        (format!("<g transform='skewX(20)'><path {line} style='vector-effect:non-scaling-stroke'/></g>"), false, Some("vector-effect")),
        ("<g transform='scale(1 2)'><path d='M9 9a9 5 30 0 1 9 9' stroke='red' vector-effect='non-scaling-stroke'/></g>".into(), false, Some("vector-effect")),
        ("<linearGradient id='g'><stop stop-color='red'/></linearGradient><g transform='scale(1 2)'><path d='M9 9h9' stroke='url(#g)' vector-effect='non-scaling-stroke'/></g>".into(), false, Some("vector-effect")),
        (format!("<path {line} paint-order='stroke'/>"), true, None),
        ("<path d='M10 10H90V90z' paint-order='stroke'/>".into(), true, None),
        ("<text x='9' y='40' stroke='red' paint-order='stroke'>a</text>".into(), false, Some("paint-order")),
        ("<text x='9' y='40' paint-order='stroke'>a</text>".into(), true, None),
        (format!("<path id='p' {line} paint-order='stroke'/><text><textPath href='#p'>a</textPath></text>"), false, Some("paint-order")),
        ("<radialGradient id='g' fr='20%'><stop stop-color='red'/></radialGradient><rect width='99' height='99' fill='url(#g)'/>".into(), false, Some("fr")),
        ("<radialGradient id='g' fr='0'><stop stop-color='red'/></radialGradient><rect width='99' height='99' fill='url(#g)'/>".into(), true, None),
        ("<rect width='99' height='99' stroke='red' stroke-dasharray='5' pathLength='100'/>".into(), true, None),
        ("<rect width='50%' height='99' stroke='red' stroke-dasharray='5' pathLength='100'/>".into(), false, Some("pathLength")),
        ("<rect width='99' height='99' rx='auto' ry='9'/>".into(), true, None),
        ("<symbol id='s' width='9' height='9'><rect width='99' height='99'/></symbol><use href='#s'/>".into(), false, Some("symbol")),
        ("<svg x='9' width='50' height='50' transform='rotate(9)'><rect width='99' height='99'/></svg>".into(), true, None),
        ("<rect width='99' height='99' transform='rotate(9)' transform-origin='9em 0'/>".into(), false, Some("transform-origin")),
        ("<rect width='99' height='99' transform-origin='9em 0'/>".into(), true, None),
        ("<rect width='99' height='99'/><hatch id='h'/>".into(), false, Some("<hatch>")),
        ("<rect width='99' height='99'/><defs><font><glyph d='M0 0'/></font></defs><view id='v'/><a:b/><metadata><x/><pattern/></metadata>".into(), true, None),
        ("<g filter='url(#f) blur(2px)'><filter id='f'/><rect width='99' height='99'/></g>".into(), true, Some("CSS filters")),
        ("<g style='display:none'><path id='p' d='M0 0h9v9z'/></g><use href='#p'/><rect width='99' height='99'/>".into(), true, Some("outside of them")),
    ] {
        // The page is checked to be strict.
        let out = inline("", &inside);
        assert_eq!(out.svg.contains("<image"), !vectors, "{inside}: {}", out.svg);
        match note {
            Some(word) => assert!(out.notes.len() == 1 && out.notes[0].contains(word), "{inside}: {:?}", out.notes),
            None => assert_eq!(out.notes, [""; 0], "{inside}"),
        }
        if !vectors {
            let doc = Document::parse(&out.svg).expect("XML");
            let still = doc.descendants().find(|n| n.has_tag_name("image")).expect("a picture");
            assert_eq!(rect(&still), [0.0, 0.0, 200.0, 200.0], "{inside}");
            assert!(still.attribute((XLINK, "href")).is_some_and(|data| data.starts_with("data:image/png;base64,")));
        }
    }
}

/// A side or a radius of nothing turns a shape off, line and all, also where it goes out as a path.
#[test]
fn shapes_without_a_size_draw_nothing() {
    let line = "stroke='red' stroke-width='5'";
    let blank = |inside: &str| {
        let out = inline("", inside);
        assert!(!out.svg.contains("<image"), "{inside}: {}", out.svg);
        assert_eq!(out.notes, [""; 0], "{inside}");
        drawn(&out.svg)[0].rgb.iter().all(|p| *p == [255; 3])
    };
    for (tag, off, on) in [
        ("rect", "x='10' y='10' width='0' height='50'", "x='10' y='10' width='5' height='50'"), ("rect", "x='10' y='10' width='50'", "x='10' y='10' width='50' height='5'"),
        ("rect", "x='10' y='10' width='50' height='0' rx='9'", "x='10' y='10' width='50' height='5' rx='9'"), ("rect", "x='60' y='60' width='-20' height='50'", "x='60' y='60' width='20' height='50'"),
        ("circle", "cx='50' cy='50' r='0'", "cx='50' cy='50' r='5'"), ("circle", "cx='50' cy='50'", "cx='50' cy='50' r='5'"), ("circle", "cx='50' cy='50' r='-9'", "cx='50' cy='50' r='9'"),
        ("ellipse", "cx='50' cy='50' rx='10' ry='0'", "cx='50' cy='50' rx='10' ry='5'"), ("ellipse", "cx='50' cy='50' rx='0' ry='10'", "cx='50' cy='50' rx='5' ry='10'"),
    ] {
        for (around, own) in [("", "pathLength='100'"), ("transform='scale(1 2)'", "vector-effect='non-scaling-stroke'")] {
            let shape = |size: &str| format!("<g {around}><{tag} {size} {line} {own}/></g>");
            assert!(blank(&shape(off)), "{}: {}", shape(off), inline("", &shape(off)).svg);
            assert!(!blank(&shape(on)), "{}", shape(on));
        }
    }
    // A line from a place to the same one is a dot if its ends are round.
    assert!(!blank(&format!("<line x1='50' y1='50' x2='50' y2='50' {line} stroke-linecap='round' pathLength='100'/>")));
}

#[test]
fn a_shader_is_a_still_frame_even_where_only_its_transform_shows_it() {
    if sheet_shaders::gpu::cpu_only() || sheet_shaders::gpu::offscreen_gpu().is_err() && std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() {
        return;
    }
    let name = &sheet_shaders::all()[0].name;
    let html = format!("<div data-t='a' style='position:absolute;left:100px;top:0;width:40px;height:40px'>\
        <div data-shader='{name}' style='position:absolute;left:300px;top:0;width:40px;height:30px;border-radius:6px'></div></div>");
    let mut doc = (*document(&html)).clone();
    // The importer may drop what it doesn't know.
    let shaded = doc.nodes.iter().find(|(_, n)| matches!(n, Layer::Element(e) if e.styles.get("border-radius").is_some())).map(|(id, _)| id.clone()).expect("layer");
    if let Some(Layer::Element(e)) = doc.nodes.get_mut(&shaded) {
        e.attributes.insert(sheet_shaders::NAME_ATTRIBUTE.into(), name.clone());
    }
    let out = picked(&Arc::new(doc), &["a"]);
    assert_eq!(out.notes, ["Shaders were rasterized as still frames."]);
    let parsed = Document::parse(&out.svg).expect("XML");
    let still = parsed.descendants().find(|n| n.has_tag_name("image")).expect("a still frame");
    assert_eq!((number(&still, "width"), number(&still, "height")), (40.0, 30.0));
    let data = still.attribute((XLINK, "href")).and_then(|v| v.strip_prefix("data:image/png;base64,")).expect("PNG");
    let png = image::load_from_memory(&sheet_db::b64::decode(data).expect("base64")).expect("picture");
    assert_eq!((png.width(), png.height()), (80, 60), "two pixels to a point");
    assert!(still.ancestors().any(|n| n.has_attribute("clip-path")), "its round corners cut it");
}

/// `placed` is what the layout says, which the file must agree with.
#[test]
fn a_box_is_where_layout_puts_it() {
    let doc = document("<div style='position:absolute;left:0;top:0;display:flex;gap:13.5px;padding:7.25px;width:333px'><b style='flex:1;height:10px'></b><div data-t='a' style='flex:2;height:20px;background:#111111'></div></div>");
    let out = page(&doc);
    let parsed = Document::parse(&out.svg).expect("XML");
    assert_near(corners(STILL, rect(&filled(&parsed, "#111111"))), corners(STILL, placed(&doc, "a")), 1e-4);
}

/// A file of `html` as it leaves through `svg_filtered`.
fn looked_over(html: &str, images: &Images, allow: fn(&Design, &str) -> bool) -> (VectorExport, usize) {
    let (out, skipped) = svg_filtered(document(html), &CaptureOptions { images, ..options(None) }, Some(allow)).expect("export");
    Document::parse(&out.svg).unwrap_or_else(|e| panic!("{e}: {}", out.svg));
    (out, skipped.len())
}

#[test]
fn a_file_that_is_looked_over_is_the_same_but_for_its_labels() {
    let html = |label: &str, ink: &str| format!("<div style='width:90px;height:40px;border-radius:9px;background:linear-gradient(red,blue)'>\
        <svg {label} width='20' height='20' viewBox='0 0 9 9'><rect {label} style='fill:#1450c8{ink}' width='9' height='9'/><text>a</text></svg><b>words</b></div>");
    let plain = page(&document(&html("", "")));
    assert_eq!(svg_filtered(document(&html("", "")), &options(None), None).expect("export").0.svg, plain.svg);
    assert_eq!(looked_over(&html("", ""), images(), |_, _| true).0.svg, plain.svg);
    let labeled = html("aria-label='A &amp; &quot;B&quot;' role='img'", ";--ink:#111;--Wide_1: 2px");
    // On its own the file is strict, and what doesn't draw stays out.
    assert_eq!(page(&document(&labeled)).svg, plain.svg);
    let (out, skipped) = looked_over(&labeled, images(), |_, _| true);
    assert_eq!((out.notes.as_slice(), skipped), (&[][..], 0));
    let parsed = Document::parse(&out.svg).expect("XML");
    let named: Vec<_> = parsed.descendants().filter_map(|n| Some((n.tag_name().name().to_owned(), n.attribute("aria-label")?, n.attribute("role")?))).collect();
    assert_eq!(named, [("svg".to_owned(), "A & \"B\"", "img"), ("rect".to_owned(), "A & \"B\"", "img")]);
    let style = parsed.descendants().filter(|n| n.has_tag_name("rect")).find_map(|n| n.attribute("style")).expect("custom properties");
    assert_eq!(style.split(';').map(|own| own.split_once(':').map(|(name, value)| (name, value.trim()))).collect::<BTreeSet<_>>(),
        BTreeSet::from([Some(("--Wide_1", "2px")), Some(("--ink", "#111"))]));
    let [a, b] = [&plain.svg, &out.svg].map(|svg| drawn(svg));
    assert!(a[0].rgb == b[0].rgb, "labels draw nothing");
}

/// Names and values an agent can store that no markup has.
#[test]
fn labels_with_hostile_names_stay_out() {
    let mut doc = (*document("<svg width='9' height='9'><rect width='9' height='9'/></svg>")).clone();
    for id in doc.nodes.keys().cloned().collect::<Vec<_>>() {
        let Some(Layer::Element(e)) = doc.nodes.get_mut(&id) else { continue };
        for name in ["aria-x\" onload=\"alert(1)", "aria-a b", "aria-<", "aria-é", "aria-a:b"] {
            e.attributes.insert(name.into(), "hostile".into());
        }
        for (name, value) in [("--a", "hostile;fill:url(http://example.com/a)"), ("--b:0;fill", "hostile"), ("--c", "hostile}"), ("--", "hostile"), ("--ok", "fine")] {
            e.styles.insert(name.into(), value.into());
        }
    }
    let (out, _) = svg_filtered(Arc::new(doc), &options(None), Some(|_, _| true)).expect("export");
    Document::parse(&out.svg).unwrap_or_else(|e| panic!("{e}: {}", out.svg));
    assert!(!out.svg.contains("hostile") && !out.svg.contains("example.com") && out.svg.matches("--ok:fine").count() == 2, "{}", out.svg);
}

#[test]
fn a_declined_svg_leaves_nothing_of_it_in_the_file() {
    let html = "<div style='width:90px;height:40px;background:#f0c020'>\
        <svg width='20' height='20' style='background:#14a050;mask:url(#m)'><mask id='m'><rect width='20' height='20' fill='#fff'/></mask><circle class='secret' r='9' fill='#c81450'/></svg>\
        <svg width='20' height='20'><style>.gone{display:none}.ink{fill:#1450c8}</style><rect class='ink' width='9' height='9'/><circle class='gone' r='9'/></svg></div>";
    // Whoever looks sees the paints that stylesheets set and not what they hide.
    let (out, skipped) = looked_over(html, images(), |doc, id| {
        let own: Vec<_> = doc.nodes.values().filter_map(Layer::as_element).collect();
        assert!(own.iter().any(|e| e.id == id));
        let fill = |tag: &str| own.iter().find(|e| e.tag == tag).and_then(|e| e.attributes.get("fill")).cloned();
        fill("circle").is_none() && fill("rect").as_deref() == Some("#1450c8")
    });
    assert_eq!(skipped, 0);
    assert!(!out.svg.contains("<circle") && !out.svg.contains("#c81450") && !out.svg.contains("<image"), "{}", out.svg);
    assert!(out.svg.contains(r##"fill="#1450c8""##), "the other one is still there: {}", out.svg);
    assert_eq!(out.notes, ["A mask inside an SVG layer could not be drawn, so nothing of the layer shows.", "Inline SVG with unsupported content or references was omitted."]);
}

/// Nobody can look over a file that another one holds.
#[test]
fn svg_files_go_out_as_pixels_where_inline_ones_are_looked_over() {
    let file = sheet_db::b64::encode(b"<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><rect width='9' height='9' fill='#c81450'/></svg>");
    let html = format!("<img src='data:image/svg+xml;base64,{file}' style='width:20px;height:20px'>");
    assert!(page(&document(&html)).svg.contains(&file));
    let (out, skipped) = looked_over(&html, images(), |_, _| true);
    assert!(!out.svg.contains("image/svg+xml") && out.svg.contains("data:image/png;base64,"), "{}", out.svg);
    assert_eq!((out.notes.as_slice(), skipped), (&[][..], 0));
}

/// XML has no way to write some characters at all.
#[test]
fn characters_xml_has_no_place_for_are_replaced_and_noted() {
    let doc = |text: &str| {
        let mut doc = (*document("<p>text</p>")).clone();
        for id in doc.nodes.keys().cloned().collect::<Vec<_>>() {
            if let Some(Layer::Text(own)) = doc.nodes.get_mut(&id) { own.text = text.into(); }
        }
        Arc::new(doc)
    };
    let out = page(&doc("A\u{1b}B"));
    assert!(out.svg.contains("A\u{fffd}B"), "{}", out.svg);
    assert_eq!(out.notes, ["Characters unsupported in XML were replaced."]);
    assert_eq!(page(&doc("A\u{fffd}B\u{85}")).notes, [""; 0]);
}
