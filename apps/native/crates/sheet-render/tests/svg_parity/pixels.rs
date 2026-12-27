//! The same design drawn by the canvas and by resvg from the exported file, pixel by pixel.
//!
//! Inside of a shape nothing may be more than 8/255 off, and along its edges nothing by more than a
//! small part of a pixel. Where the canvas has a limit of its own, the case names it and has the
//! canvas draw the same picture another way.

use crate::render::*;
use crate::strict::check;

/// How far off an edge may be, in pixels, where the two renderers smooth a curve on their own.
const CURVE: f32 = 0.125;
/// The same for letters, which the canvas draws thicker, like macOS.
const LETTER: f32 = 0.3;

struct Case {
    html: String,
    /// What the canvas draws instead, and why.
    like: Option<(&'static str, String)>,
    edge: Option<f32>,
    limit: Option<&'static str>,
    text: Option<Text>,
    /// A word of each thing the file has to say about itself.
    notes: &'static [&'static str],
}

#[derive(Clone, Copy, PartialEq)]
enum Text {
    Level,
    /// Runs down, turned to the right.
    Down,
}

/// Layers in a white square of 200 by 200.
fn case(layers: impl AsRef<str>) -> Case {
    Case { html: square(layers.as_ref()), like: None, edge: None, limit: None, text: None, notes: &[] }
}

/// A layer of 100 by 100 in the middle.
fn layer(style: impl AsRef<str>) -> Case {
    case(layer_of(style.as_ref()))
}

fn layer_of(style: &str) -> String {
    div("50px", "50px", "100px", "100px", style, "")
}

/// A layer of 120 by 120 in the middle, border and all.
fn framed(style: impl AsRef<str>) -> Case {
    case(div("40px", "40px", "120px", "120px", &format!("box-sizing:border-box;{}", style.as_ref()), ""))
}

/// Letters, drawn as outlines.
fn text(style: impl AsRef<str>, words: impl AsRef<str>) -> Case {
    case(paragraph(style.as_ref(), words.as_ref())).letters()
}

fn paragraph(style: &str, words: &str) -> String {
    format!("<p style='position:absolute;left:20px;top:20px;width:160px;margin:0;{style}'>{words}</p>")
}

fn square(layers: &str) -> String {
    format!("<div data-t='root' style='position:absolute;left:0;top:0;width:200px;height:200px;background:#fff;overflow:hidden'>{layers}</div>")
}

fn div(left: &str, top: &str, width: &str, height: &str, style: &str, inside: &str) -> String {
    format!("<div style='position:absolute;left:{left};top:{top};width:{width};height:{height};{style}'>{inside}</div>")
}

/// An inline SVG that covers the square, one unit to a point.
fn drawing(inside: &str) -> String {
    format!("<svg viewBox='0 0 200 200' width='200' height='200' style='position:absolute;left:0;top:0'>{inside}</svg>")
}

/// An inline SVG 100 points large in the middle.
fn icon(attributes: &str, style: &str, inside: &str) -> String {
    format!("<svg width='100' height='100' {attributes} style='position:absolute;left:50px;top:50px;{style}'>{inside}</svg>")
}

/// A PNG as CSS and HTML name one.
fn picture(width: u32, height: u32, color: impl Fn(u32, u32) -> [u8; 4]) -> String {
    let picture = image::RgbaImage::from_fn(width, height, |x, y| image::Rgba(color(x, y)));
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut bytes, image::ImageFormat::Png).expect("PNG");
    format!("data:image/png;base64,{}", sheet_db::b64::encode(bytes.get_ref()))
}

/// A smooth picture of 80 by 40, with a color of its own in each corner.
fn photo() -> String {
    picture(80, 40, |x, y| [(x * 3) as u8, (y * 6) as u8, (200 - x - y) as u8, 255])
}

/// A square 20 pixels wide with another one in it, not quite in the middle.
fn stamp() -> String {
    picture(20, 20, |x, y| if (5..15).contains(&x) && (3..12).contains(&y) { [200, 20, 80, 255] } else { [20, 80, 200, 128] })
}

impl Case {
    /// Shapes with round or slanted edges.
    fn curved(self) -> Self {
        Self { edge: Some(CURVE), ..self }
    }

    fn letters(self) -> Self {
        Self { edge: Some(LETTER), text: Some(Text::Level), ..self }
    }

    /// What the canvas can't draw as CSS says, and layers that look the same.
    fn like(self, why: &'static str, layers: impl AsRef<str>) -> Self {
        Self { like: Some((why, square(layers.as_ref()))), ..self }
    }

    /// How far off the canvas is, where nothing it draws looks the same.
    fn limit(self, why: &'static str, edge: f32) -> Self {
        Self { edge: Some(edge), limit: Some(why), ..self }
    }

    fn notes(self, notes: &'static [&'static str]) -> Self {
        Self { notes, ..self }
    }

    /// The file, once it is well-formed and says what it should.
    fn file(&self) -> String {
        let doc = document(&self.html);
        let out = export(&doc, &[&node(&doc, "root")], self.text.is_some());
        check(&out.svg);
        let said = out.notes.len() == self.notes.len() && out.notes.iter().zip(self.notes).all(|(note, word)| note.contains(word));
        assert!(said, "{:?} should be about {:?}", out.notes, self.notes);
        out.svg
    }

    fn canvas(&self) -> Option<Picture> {
        let doc = document(self.like.as_ref().map_or(&self.html, |(_, html)| html));
        canvas(&doc, &node(&doc, "root"))
    }

    /// What is wrong with a file, next to the canvas.
    fn wrong(&self, canvas: &Picture, svg: &str) -> Option<String> {
        let [plain, fine] = drawn(svg);
        let found = match self.text {
            None => gap(canvas, &[plain, fine]),
            Some(Text::Level) => text_gap(canvas, &[plain, fine]),
            Some(Text::Down) => text_gap(&canvas.turned(), &[plain.turned(), fine.turned()]),
        };
        let right = match self.edge {
            Some(edge) => found.inside == 0 && found.edge <= edge,
            None => found.over == 0,
        };
        (!right).then(|| format!("{found:?}, {}", self.like.as_ref().map(|(why, _)| *why).or(self.limit).unwrap_or("which the canvas draws as CSS says")))
    }

    fn check(&self, name: &str) {
        let svg = self.file();
        let Some(canvas) = self.canvas() else { return };
        if let Some(wrong) = self.wrong(&canvas, &svg) {
            let [_, fine] = drawn(&svg);
            panic!("{wrong}\ncanvas {}\nfile {}\n{svg}", canvas.save(&format!("{name}-canvas")).display(), fine.save(&format!("{name}-file")).display());
        }
    }
}

macro_rules! alike {
    ($($name:ident: $case:expr;)*) => {
        $(#[test] fn $name() { $case.check(stringify!($name)); })*
    };
}

/// Round dots of 6 points with their middles at `at`, as little boxes. The canvas would put them on
/// whole pixels if they weren't turned, which doesn't show.
fn dots(at: impl IntoIterator<Item = [f32; 2]>) -> String {
    at.into_iter().map(|[x, y]| {
        div("0", "0", "6px", "6px", &format!("border-radius:3px;background:#1450c8;transform:translate({}px,{}px) rotate(45deg)", x - 3.0, y - 3.0), "")
    }).collect()
}

const DOTS: &str = "the canvas dots round corners with squares, and doesn't smooth the dots of straight sides";
const FILL: &str = "on the canvas the background shows along the outside of an opaque border";
const CIRCLE: &str = "the canvas has inline SVG drawn by a painter with a circle of few corners";
const STOPS: &str = "the canvas keeps 16 stops of a gradient";
const HARD: &str = "the canvas doesn't smooth where one color ends and the next begins";
const ORDER: &str = "the canvas fills the shapes of simple inline SVG first, whatever their paint order";
const TWICE: &str = "two soft edges are in the same place, and the canvas and resvg mix them on their own";

mod borders {
    use super::*;

    alike! {
        square: framed("border:3px solid #1450c8;background:#f0c020");
        round: framed("border:4px solid #1450c8;border-radius:16px;background:#f0c020").curved();
        fractions: framed("border:1.5px solid #1450c8;border-radius:7.5px;background:#f0c020");
        see_through: framed("border:8px solid rgba(20,80,200,.5);border-radius:16px;background:#f0c020").curved();
        see_through_on_see_through: framed("border:8px solid rgba(20,80,200,.5);border-radius:16px;background:rgba(240,192,32,.5)").curved();
        around_a_gradient: framed("border:8px solid rgba(20,80,200,.5);border-radius:12px;background:linear-gradient(90deg,#f0c020,#c81450)").curved();
        opaque_around_a_gradient: framed("border:8px solid #1450c8;border-radius:12px;background:linear-gradient(90deg,#f0c020,#c81450)").curved()
            .like(FILL, div("40px", "40px", "120px", "120px", "border-radius:12px;background:#1450c8", &div("8px", "8px", "104px", "104px", "border-radius:4px;background:linear-gradient(90deg,#f0c020,#c81450)", "")));
        small_radius: framed("border:12px solid #1450c8;border-radius:3px;background:#f0c020");
        radius_of_half_the_width: framed("border:12px solid #1450c8;border-radius:6px;background:#f0c020");
        elliptical: framed("border:8px solid #1450c8;border-radius:40px/20px;background:#f0c020").curved();
        mixed_corners: framed("border:8px solid #1450c8;border-radius:40px 0 12px 60px;background:#f0c020").curved();
        double: framed("border:9px double #1450c8;background:#f0c020");
        double_round: framed("border:10px double #1450c8;border-radius:24px;background:#f0c020").curved();
        dashed: framed("border:4px dashed #1450c8;background:#f0c020");
        dashed_round: framed("border:4px dashed #1450c8;border-radius:20px;background:#f0c020").curved();
        dotted: framed("border:6px dotted #1450c8;background:#f0c020").curved().like(DOTS, {
            // Eleven to a side, the gaps a little shorter than a dot.
            let at = |k: usize| 43.0 + 11.4 * k as f32;
            div("40px", "40px", "120px", "120px", "background:#f0c020", "")
                + &dots((0..10).flat_map(|k| [[at(k), 43.0], [157.0, at(k)], [200.0 - at(k), 157.0], [43.0, 200.0 - at(k)]]))
        });
        dotted_round: framed("border:6px dotted #1450c8;border-radius:20px;background:#f0c020").curved().like(DOTS, {
            // Once around the middle of the border: four sides of 80 and four quarters of radius 17.
            let quarter = 17.0 * std::f32::consts::FRAC_PI_2;
            let step = 4.0 * (80.0 + quarter) / 36.0;
            let at = |k: usize| {
                let along = step * (k as f32 + 0.25);
                let (side, rest) = ((along / (80.0 + quarter)) as usize, along % (80.0 + quarter));
                let turn = (rest - 80.0).max(0.0) / 17.0;
                let [x, y] = [rest.min(80.0) - 40.0 + 17.0 * turn.sin(), -40.0 - 17.0 * turn.cos()];
                let [x, y] = [[x, y], [-y, x], [-x, -y], [y, -x]][side];
                [100.0 + x, 100.0 + y]
            };
            div("40px", "40px", "120px", "120px", "border-radius:20px;background:#f0c020", "") + &dots((0..36).map(at))
        });
        groove: framed("border:10px groove #808080;background:#f0c020");
        inset: framed("border:10px inset #808080;background:#f0c020");
        sides: framed("border-style:solid;border-width:4px 12px 20px 8px;border-color:#1450c8 #c81450 #14a050 #202020;background:#f0c020").curved();
        sides_of_their_own_styles: framed("border-top:6px dashed #1450c8;border-right:6px solid #c81450;border-bottom:6px dashed #14a050;border-left:9px double #202020;background:#f0c020").curved();
        sides_around_round_corners: framed("border-style:solid;border-width:4px 12px 20px 8px;border-color:#1450c8 #c81450 #14a050 #202020;border-radius:30px").limit("the canvas draws the round sides of such a border with few points", 0.5);
        uneven: framed("border-style:solid;border-width:4px 12px 20px 8px;border-color:#1450c8;border-radius:30px;background:#f0c020").curved()
            .like("the canvas rounds the inside of an uneven border with circles", div("40px", "40px", "120px", "120px", "border-radius:30px;background:#1450c8",
                &div("8px", "4px", "100px", "96px", "border-radius:22px 18px 18px 22px/26px 26px 10px 10px;background:#f0c020", "")));
        one_side: framed("border-bottom:6px solid #c81450;border-radius:20px;background:#f0c020").curved()
            .like("the canvas rounds the inside of an uneven border with circles",
                div("40px", "100px", "120px", "60px", "overflow:hidden", &div("0", "-60px", "120px", "120px", "border-radius:20px;background:#c81450", ""))
                    + &div("40px", "40px", "120px", "114px", "border-radius:20px 20px 20px 20px/20px 20px 14px 14px;background:#f0c020", "")).limit(TWICE, 0.25);
        triangle: case(div("40px", "40px", "0", "0", "border-left:50px solid transparent;border-right:50px solid transparent;border-bottom:80px solid #c81450", "")).curved();
        triangle_with_four_sides: case(div("40px", "40px", "0", "0", "border:50px solid transparent;border-bottom-color:#c81450", "")).curved();
        tab_underline: framed("border:8px solid transparent;border-bottom-color:#c81450;background:#f0c020").curved();
        spinner: framed("border:12px solid transparent;border-top-color:#c81450;border-radius:60px").limit("the canvas draws the round sides of such a border with few points", 0.5);
        spinner_on_a_faint_ring: framed("border:12px solid rgba(20,80,200,.2);border-top-color:#c81450;border-radius:60px").limit("the canvas draws the round sides of such a border with few points", 0.5);
        clear_sides: framed("border:8px solid transparent;border-radius:16px;background:#f0c020").curved();
        faded_sides: framed("border:8px solid transparent;border-bottom-color:#c81450;background:#f0c020;opacity:.5").curved();
        outline: layer("background:#f0c020;outline:4px solid #1450c8");
        outline_with_an_offset: layer("background:#f0c020;border-radius:12px;outline:4px solid #1450c8;outline-offset:6px").curved();
        outline_inside: layer("background:#f0c020;outline:4px solid rgba(20,80,200,.5);outline-offset:-10px");
        outline_double: layer("background:#f0c020;border-radius:12px;outline:9px double #1450c8;outline-offset:2px").curved();
        outline_dashed: layer("background:#f0c020;outline:4px dashed #1450c8;outline-offset:6px")
            .like("the canvas dashes a square outline once around, and not side by side as it does a border",
                div("40px", "40px", "120px", "120px", "box-sizing:border-box;border:4px dashed #1450c8", "") + &layer_of("background:#f0c020"));
        outline_dashed_round: layer("background:#f0c020;border-radius:20px;outline:4px dashed #1450c8;outline-offset:4px").curved();
    }
}

mod shadows {
    use super::*;

    alike! {
        soft: layer("background:#f0c020;border-radius:12px;box-shadow:0 8px 24px rgba(0,0,0,.5)").curved();
        small: layer("background:#f0c020;box-shadow:0 1px 3px rgba(0,0,0,.6)");
        hard: layer("background:#f0c020;box-shadow:10px 10px 0 0 #1450c8");
        under_a_see_through_layer: layer("background:rgba(240,192,32,.4);border-radius:12px;box-shadow:0 8px 24px rgba(0,0,0,.5)");
        around_an_empty_layer: layer("border-radius:12px;box-shadow:6px 8px 20px 4px rgba(20,80,200,.8)");
        many: layer("background:#f0c020;border-radius:12px;box-shadow:0 0 0 4px #c81450,0 0 0 10px #1450c8,0 12px 30px 6px rgba(0,0,0,.6)").curved()
            .like("on the canvas each shadow shows along the edge of the one above it", layer_of("border-radius:12px;box-shadow:0 12px 30px 6px rgba(0,0,0,.6)")
                + &div("40px", "40px", "120px", "120px", "border-radius:22px;background:#1450c8", "") + &div("46px", "46px", "108px", "108px", "border-radius:16px;background:#c81450", "") + &layer_of("border-radius:12px;background:#f0c020"));
        spread_around_tight_corners: layer("background:#f0c020;border-radius:4px;box-shadow:0 0 0 16px #1450c8").curved();
        shrunk: layer("background:#f0c020;border-radius:12px;box-shadow:0 24px 20px -12px rgba(0,0,0,.8)").curved();
        large: layer("background:#f0c020;border-radius:50px;box-shadow:0 0 80px 10px rgba(20,80,200,.9)").curved();
        inside: layer("background:#f0c020;border-radius:20px;box-shadow:inset 0 4px 16px rgba(0,0,0,.7)").curved();
        inside_with_spread: layer("background:#f0c020;border-radius:20px;box-shadow:inset 6px 8px 10px 6px rgba(20,80,200,.7)").curved();
        inside_square: layer("background:#f0c020;box-shadow:inset 0 0 0 5px #1450c8");
        inside_hard: layer("background:#f0c020;border-radius:20px;box-shadow:inset 0 0 0 5px #1450c8").limit(TWICE, 0.25);
        inside_a_see_through_border: layer("box-sizing:border-box;background:#f0c020;border:6px solid rgba(20,80,200,.6);box-shadow:inset 0 0 12px rgba(0,0,0,.9)");
        inside_an_opaque_border: layer("box-sizing:border-box;background:linear-gradient(#f0c020,#c81450);border:6px solid #1450c8;border-radius:20px;box-shadow:inset 0 0 12px rgba(0,0,0,.9),0 4px 10px rgba(0,0,0,.4)").curved()
            .like(FILL, div("50px", "50px", "100px", "100px", "border-radius:20px;background:#1450c8;box-shadow:0 4px 10px rgba(0,0,0,.4)",
                &div("6px", "6px", "88px", "88px", "border-radius:14px;background:linear-gradient(#f0c020,#c81450);box-shadow:inset 0 0 12px rgba(0,0,0,.9)", "")));
        ball: case(div("20px", "20px", "160px", "160px", "box-sizing:border-box;border:4px solid #1450c8;border-radius:80px;background:radial-gradient(circle at 30% 30%,#fff,#f0c020 40%,#c81450);box-shadow:inset 0 0 20px rgba(0,0,0,.5),0 10px 20px rgba(0,0,0,.3)", "")).curved()
            .like(FILL, div("20px", "20px", "160px", "160px", "border-radius:80px;background:#1450c8;box-shadow:0 10px 20px rgba(0,0,0,.3)",
                &div("4px", "4px", "152px", "152px", "border-radius:76px;background:radial-gradient(circle at 30% 30%,#fff,#f0c020 40%,#c81450);box-shadow:inset 0 0 20px rgba(0,0,0,.5)", "")));
    }
}

mod effects {
    use super::*;

    alike! {
        blur: layer("background:#1450c8;border-radius:12px;filter:blur(6px)");
        blur_of_a_pixel: layer("background:#1450c8;filter:blur(1px)");
        drop_shadow: layer("background:#f0c020;border-radius:12px;filter:drop-shadow(6px 8px 6px rgba(0,0,0,.6))").curved();
        drop_shadow_of_what_is_inside: case(div("50px", "50px", "100px", "100px", "filter:drop-shadow(4px 4px 4px rgba(0,0,0,.7))",
            &(div("10px", "10px", "30px", "30px", "background:#c81450", "") + &div("60px", "50px", "60px", "30px", "background:#1450c8;border-radius:15px", ""))));
        colors: layer("background:linear-gradient(90deg,#f0c020,#1450c8);filter:sepia(.5) saturate(2) hue-rotate(40deg) brightness(1.3) contrast(.8)");
        gray: layer("background:#1450c8;filter:grayscale(1)");
        inverted_and_faded: layer("background:#1450c8;filter:invert(1) opacity(.5)");
        one_after_the_other: layer("background:#1450c8;filter:brightness(3) blur(4px) drop-shadow(10px 10px 0 #c81450)");
        fading_a_group: case(div("50px", "50px", "100px", "100px", "opacity:.5;background:#f0c020", &div("30px", "30px", "100px", "30px", "background:#1450c8", "")));
        fading_a_shadow: layer("background:#1450c8;opacity:.5;box-shadow:0 10px 20px #000");
        blending: case(div("20px", "20px", "100px", "100px", "background:#f0c020", "") + &div("50px", "50px", "100px", "100px", "background:#1450c8;mix-blend-mode:multiply", "")).notes(&["Blend modes"]);
        blending_apart: case(div("0", "0", "200px", "100px", "background:#f0c020", "")
            + &div("40px", "40px", "120px", "120px", "z-index:1", &div("0", "0", "80px", "80px", "background:#1450c8;mix-blend-mode:multiply", "")))
            .notes(&["Blend modes"])
            .like("the canvas lets a layer mix with what is behind the group around it", div("0", "0", "200px", "100px", "background:#f0c020", "") + &div("40px", "40px", "80px", "80px", "background:#1450c8", ""));
        no_backdrop: case(div("0", "0", "100px", "200px", "background:#f0c020", "") + &div("40px", "40px", "120px", "120px", "backdrop-filter:blur(10px);background:rgba(255,255,255,.3)", ""))
            .notes(&["Backdrop"])
            .like("SVG 1.1 has no way to blur what is behind a layer", div("0", "0", "100px", "200px", "background:#f0c020", "") + &div("40px", "40px", "120px", "120px", "background:rgba(255,255,255,.3)", ""));
        z_order: case(div("30px", "30px", "80px", "80px", "background:#1450c8;z-index:3", "") + &div("60px", "60px", "80px", "80px", "background:#c81450;z-index:1", "") + &div("90px", "90px", "80px", "80px", "background:#f0c020;z-index:2", ""));
    }
}

mod transforms {
    use super::*;

    alike! {
        turned: layer("background:#f0c020;transform:rotate(20deg)").curved();
        turned_with_a_border: layer("box-sizing:border-box;background:#f0c020;border:6px solid #1450c8;transform:rotate(20deg)").limit("the canvas cuts the tip off a corner that is turned", 0.35);
        turned_with_a_shadow: layer("background:#f0c020;transform:rotate(20deg);box-shadow:0 10px 10px rgba(0,0,0,.6)");
        turned_twice: case(div("50px", "50px", "100px", "100px", "background:#f0c020;transform:rotate(10deg) translate(5px,3px)",
            &div("20px", "20px", "60px", "60px", "background:#1450c8;transform:rotate(30deg) scale(.8);transform-origin:0% 0%", ""))).limit("the canvas smooths the edges of turned layers more", 0.25);
        turned_about_a_point: layer("background:#f0c020;transform:rotate(20deg);transform-origin:10px 80px").curved();
        turned_about_a_point_from_an_edge: layer("background:#f0c020;transform:rotate(-15deg) scale(.9);transform-origin:calc(100% - 20px) 25%").curved();
        turned_about_a_point_outside: layer("background:#f0c020;transform:rotate(10deg);transform-origin:-30px 130px").curved();
        skewed: layer("background:linear-gradient(90deg,#f0c020,#1450c8);transform:skew(12deg,5deg) scale(.8,1.1)").curved();
        flipped: layer("background:linear-gradient(90deg,#f0c020,#1450c8);transform:scale(-1,.5)");
    }
}

mod gradients {
    use super::*;

    /// A layer in the middle that isn't square.
    fn wide(style: &str) -> Case {
        case(div("50px", "50px", "120px", "70px", style, ""))
    }

    alike! {
        linear: layer("background:linear-gradient(90deg,#f0c020,#1450c8)");
        at_an_angle: layer("background:linear-gradient(33deg,#f0c020,#1450c8)");
        to_a_corner: wide("background:linear-gradient(to top right,#f0c020,#1450c8 40%,#c81450)");
        past_the_edges: layer("background:linear-gradient(90deg,#f0c020 -40%,#1450c8 130%)");
        fading: layer("background:linear-gradient(90deg,#c81450,rgba(20,80,200,0))");
        fading_to_nothing: layer("background:linear-gradient(90deg,#c81450,transparent)");
        fading_in_and_out: layer("background:linear-gradient(90deg,rgba(200,20,80,.9),rgba(20,80,200,.1),rgba(20,200,80,.6))");
        in_oklab: layer("background:linear-gradient(90deg in oklab,#f0c020,#1450c8)");
        long: {
            let list = |from: u32| (from..=from + 10).map(|i| format!("rgb({},{},{})", i * 53 % 256, i * 97 % 256, i * 151 % 256)).collect::<Vec<_>>();
            let half = |from: u32| format!("background:linear-gradient(90deg,{})", list(from).join(","));
            layer(format!("background:linear-gradient(90deg,{},{})", list(0).join(","), list(10)[1..].join(",")))
                .like(STOPS, div("50px", "50px", "50px", "100px", &half(0), "") + &div("100px", "50px", "50px", "100px", &half(10), ""))
        };
        radial: layer("background:radial-gradient(#f0c020,#1450c8)");
        radial_circle: wide("background:radial-gradient(circle farthest-side at 30% 40%,#f0c020,#1450c8 60%,#c81450)");
        radial_closest_side: wide("background:radial-gradient(closest-side at 30% 40%,#f0c020,#1450c8)");
        radial_ellipse: wide("background:radial-gradient(30px 50px at 40px 30px,#f0c020,#1450c8)");
        repeating: layer("background:repeating-linear-gradient(90deg,#f0c020,#1450c8 25px)");
        repeating_circles: layer("background:repeating-radial-gradient(circle,#f0c020 0 6px,#1450c8 6px 14px)");
        repeating_at_an_angle: layer("background:repeating-linear-gradient(45deg,#f0c020 0 10px,#1450c8 10px 20px)").limit(HARD, 0.5)
            .like("the canvas starts each period of a slanted gradient on a whole pixel", div("50px", "50px", "100px", "100px", "overflow:hidden",
                &div("0", "0", "160px", "200px", "background:repeating-linear-gradient(90deg,#f0c020 0 10px,#1450c8 10px 20px);transform-origin:0% 50%;transform:rotate(-45deg)", "")));
        conic_wedges: layer("background:conic-gradient(#f0c020 0 25%,#1450c8 25% 60%,#c81450 60%)").curved().like(HARD, {
            let wedge = |color: &str, points: &str| div("50px", "50px", "100px", "100px", &format!("background:{color};clip-path:polygon({points})"), "");
            // 60% of the way around is 36 degrees past straight down.
            wedge("#c81450", "0 0,50% 0,50% 50%,50% 100%,0 100%") + &wedge("#1450c8", "50% 50%,100% 50%,100% 100%,13.672873% 100%") + &wedge("#f0c020", "50% 0,100% 0,100% 50%,50% 50%")
        });
        conic_wedges_in_a_circle: layer("border-radius:50px;background:conic-gradient(from 30deg at 40% 60%,#f0c020 0 25%,#1450c8 25% 60%,#c81450 60%)").limit(HARD, 0.5);
        conic: layer("background:conic-gradient(#f0c020,#1450c8,#f0c020)").notes(&["conic"]);
        under_a_border: layer("box-sizing:border-box;border:10px solid rgba(0,0,0,.2);background:linear-gradient(90deg,#f0c020,#1450c8)");
        from_the_border: layer("box-sizing:border-box;border:10px solid rgba(0,0,0,.2);background:linear-gradient(90deg,#f0c020,#1450c8);background-origin:border-box");
    }
}

mod backgrounds {
    use super::*;

    alike! {
        tiles: layer("background:linear-gradient(90deg,#f0c020,#1450c8) 5px 7px/20px 25px");
        slanted_tiles: layer("background:linear-gradient(30deg,#f0c020,#1450c8) 5px 7px/20px 25px");
        a_row_of_tiles: layer("background:linear-gradient(#f0c020,#1450c8) 0 20px/30px 40px repeat-x #ccc");
        one_tile: layer("background:linear-gradient(90deg,#f0c020,#1450c8) 20px 30px/50px 40px no-repeat #ccc");
        many_tiles: layer("background:linear-gradient(90deg,#f0c020 50%,#1450c8 50%) 0 0/4px 4px");
        more_tiles_than_a_file_should_have: layer("background:radial-gradient(#f0c020,#1450c8) 0 0/4px 4px").notes(&["pattern"]);
        tiles_of_part_of_a_pixel: layer("background:radial-gradient(#f0c020,#1450c8) 0 0/13.7px 21.3px").notes(&["pattern"]);
        bands_of_part_of_a_pixel: layer("background:linear-gradient(90deg,#f0c020,#1450c8) 0 0/13.7px 21.3px");
        a_grid: layer("background-image:linear-gradient(#1450c8 1px,transparent 1px),linear-gradient(90deg,#1450c8 1px,transparent 1px);background-size:20px 20px");
        a_field_of_dots: layer("background:radial-gradient(circle,#1450c8 3px,transparent 3.5px) 0 0/20px 20px #f0c020");
        a_checkerboard: layer("background:conic-gradient(#ccc 25%,#fff 0 50%,#ccc 0 75%,#fff 0) 0 0/20px 20px");
        blended: layer("background:linear-gradient(90deg,#f0c020,#1450c8),#c81450;background-blend-mode:multiply").notes(&["Blended"]);
        a_picture: layer(format!("background:url({}) 30% 60%/cover", photo()));
        tiles_of_a_picture: layer(format!("background:url({}) 5px 5px", stamp()));
        inside_the_border: layer("box-sizing:border-box;border:10px dashed #c81450;background:#1450c8;background-clip:padding-box");
        each_layer_in_its_own_part: layer("box-sizing:border-box;padding:15px;border:10px dashed #c81450;background:linear-gradient(90deg,#f0c020,#1450c8),linear-gradient(#c0e0ff,#80a0c0);background-clip:content-box,padding-box");
        inside_the_padding: layer("box-sizing:border-box;padding:15px;border-radius:20px;background:linear-gradient(#f0c020,#1450c8);background-clip:content-box").curved();
    }
}

mod clips {
    use super::*;

    fn overflowing(style: &str) -> Case {
        case(div("50px", "50px", "100px", "100px", &format!("box-sizing:border-box;overflow:hidden;background:#f0c020;{style}"), &div("-20px", "40px", "140px", "80px", "background:#c81450", "")))
    }

    alike! {
        overflow: overflowing("border:8px solid rgba(20,80,200,.5)");
        overflow_round: overflowing("border:8px solid #1450c8;border-radius:24px").limit(TWICE, 0.25);
        overflow_round_and_see_through: overflowing("border:8px solid rgba(20,80,200,.5);border-radius:24px").limit(TWICE, 0.25);
        overflow_twice: case(div("30px", "30px", "140px", "140px", "overflow:hidden;border-radius:30px;background:#eee",
            &div("40px", "40px", "140px", "140px", "overflow:hidden;border-radius:20px;background:#f0c020", &div("-20px", "30px", "200px", "30px", "background:#1450c8", "")))).curved();
        circle: layer("background:#1450c8;clip-path:circle(40px at 50px 50px)").curved();
        ellipse: layer("background:#1450c8;clip-path:ellipse(50px 30px at 50% 50%)").curved();
        inset: layer("background:#1450c8;clip-path:inset(10px 20px 30px 5px round 12px)").curved();
        polygon: layer("background:linear-gradient(#f0c020,#1450c8);clip-path:polygon(50% 0,100% 100%,0 100%)");
        star: layer("background:#1450c8;clip-path:polygon(50% 0,80% 100%,0 35%,100% 35%,20% 100%)");
        star_with_a_hole: layer("background:#1450c8;clip-path:polygon(evenodd,50% 0,80% 100%,0 35%,100% 35%,20% 100%)");
        turned: layer("background:#1450c8;clip-path:inset(10px);transform:rotate(30deg)").curved();
        shadow: layer("background:#1450c8;box-shadow:0 0 0 10px #c81450;clip-path:inset(-10px 20px 0 0)")
            .like("on the canvas nothing past a layer with a clip shows", div("50px", "40px", "80px", "10px", "background:#c81450", "") + &div("50px", "50px", "80px", "100px", "background:#1450c8", ""));
        mask: layer("background:#1450c8;mask-image:linear-gradient(90deg,#000,transparent)");
        mask_by_alpha_and_not_by_color: layer("background:#1450c8;mask-image:linear-gradient(90deg,red,rgba(255,255,255,.3))");
        mask_radial: layer("background:#1450c8;mask-image:radial-gradient(circle,rgba(0,0,0,.8) 20px,transparent 45px)");
        mask_of_what_is_inside: case(div("50px", "50px", "100px", "100px", "background:#1450c8;mask-image:linear-gradient(#000,rgba(0,0,0,.2))", &div("20px", "20px", "30px", "30px", "background:#f0c020", "")));
        mask_in_one_place: layer("background:#1450c8;mask-image:linear-gradient(#000,#000);mask-size:40px 60px;mask-position:20px 10px;mask-repeat:no-repeat")
            .like("the canvas blurs the edges of masks", div("70px", "60px", "40px", "60px", "background:#1450c8", ""));
        mask_tiles: layer("background:#1450c8;mask-image:radial-gradient(circle,#000 5px,transparent 6px);mask-size:20px 20px")
            .like("the canvas blurs the edges of masks", div("50px", "50px", "100px", "100px", "background:radial-gradient(circle,#1450c8 5px,transparent 6px) 0 0/20px 20px", ""));
    }
}

mod pictures {
    use super::*;

    fn img(src: &str, style: &str) -> Case {
        case(format!("<img src='{src}' style='position:absolute;left:50px;top:50px;width:100px;height:100px;{style}'>"))
    }

    /// A file of its own, with a circle in it.
    fn vectors() -> String {
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='40' viewBox='0 0 40 40'><rect width='40' height='20' fill='#1450c8'/><circle cx='20' cy='25' r='10' fill='#c81450'/></svg>";
        format!("data:image/svg+xml;base64,{}", sheet_db::b64::encode(svg.as_bytes()))
    }

    alike! {
        fill: img(&photo(), "object-fit:fill");
        contain: img(&photo(), "object-fit:contain;background:#ccc");
        cover: img(&photo(), "object-fit:cover");
        cover_from_a_corner: img(&photo(), "object-fit:cover;object-position:10% 100%");
        as_it_is: img(&photo(), "object-fit:none;object-position:20px 5px;background:#ccc");
        round: img(&photo(), "object-fit:cover;border-radius:30px").curved();
        padded: img(&photo(), "box-sizing:border-box;padding:12px;border:4px solid #1450c8;background:#f0c020");
        broken: img("data:image/png;base64,AAAA", "").notes(&["broken"]);
        a_vector_file: img(&vectors(), "left:40px;top:40px;width:120px;height:120px").curved().notes(&["SVG image files"])
            .like(CIRCLE, div("40px", "40px", "120px", "60px", "background:#1450c8", "") + &div("70px", "85px", "60px", "60px", "border-radius:30px;background:#c81450", ""));
        a_shader: case(format!("<div data-shader='{}' style='position:absolute;left:50px;top:50px;width:100px;height:100px;border-radius:20px'></div>", sheet_shaders::all()[0].name)).curved().notes(&["Shaders"]);
    }
}

mod inline {
    use super::*;

    alike! {
        see_through_current_color: case("<svg viewBox='0 0 200 200' width='200' height='200' style='position:absolute;left:0;top:0;color:rgba(20,80,200,.5)' fill='none' stroke='currentColor' stroke-width='12' stroke-linecap='round' stroke-linejoin='round'>\
            <path d='M40 40L160 160'/><rect x='60' y='100' width='40' height='60' stroke='none' fill='currentColor'/></svg>");
        colors_by_element: case("<svg viewBox='0 0 200 200' width='200' height='200' style='position:absolute;left:0;top:0;color:#1450c8'>\
            <rect x='20' y='20' width='60' height='60' fill='currentColor'/><g style='color:#c81450'><rect x='100' y='20' width='60' height='60' fill='currentColor'/></g></svg>");
        styles_of_the_root: case(icon("viewBox='0 0 25 25' stroke='#c81450'", "fill:#1450c8;opacity:.6", "<path style='stroke-width:2px' d='M4 4h16v16h-16z'/>"))
            .like("the canvas skips what CSS says about shapes in inline SVG", div("50px", "50px", "100px", "100px", "opacity:.6", &div("12px", "12px", "72px", "72px", "box-sizing:border-box;border:8px solid #c81450;background:#1450c8", "")));
        ids_used_twice: case(icon("viewBox='0 0 24 24'", "", "<defs><linearGradient id='clip1' x1='0' x2='1'><stop offset='0' stop-color='#f0c020'/><stop offset='1' stop-color='#1450c8'/></linearGradient>\
                <clipPath id='__sh_1'><circle cx='12' cy='12' r='9'/></clipPath></defs><rect width='24' height='24' fill='url(#clip1)' clip-path='url(#__sh_1)'/>")
            + "<svg viewBox='0 0 24 24' width='40' height='40' style='position:absolute;left:0;top:0'><defs><linearGradient id='clip1'><stop offset='0' stop-color='#c81450'/></linearGradient></defs><rect width='24' height='24' fill='url(#clip1)'/></svg>").curved()
            .like(CIRCLE, div("50px", "50px", "100px", "100px", "background:linear-gradient(90deg,#f0c020,#1450c8);clip-path:circle(37.5px)", "") + &div("0", "0", "40px", "40px", "background:#c81450", ""));
        a_group: case(drawing("<defs><clipPath id='all'><rect width='200' height='200'/></clipPath></defs><g clip-path='url(#all)'><g transform='rotate(15 100 100)' opacity='.5'>\
            <rect x='40' y='40' width='80' height='80' fill='#1450c8'/><rect x='80' y='80' width='80' height='80' fill='#c81450'/></g></g>"));
        a_hole: case(icon("viewBox='0 0 24 24'", "", "<path fill-rule='evenodd' fill='#1450c8' d='M2 2h20v20h-20zM7 7h10v10h-10z'/>")).curved();
        a_shape_used_twice: case(icon("viewBox='0 0 24 24'", "", "<defs><path id='p' d='M0 0h6v6z'/></defs><use href='#p' x='2' y='2' fill='#1450c8'/><use xlink:href='#p' x='12' y='12' fill='#c81450'/>")).curved();
        shapes: case(icon("viewBox='0 0 25 25' fill='#1450c8'", "", "<path d='M2 2h20v20z'/><circle cx='8' cy='16' r='5' fill='#c81450'/>")).curved()
            .like(CIRCLE, div("50px", "50px", "100px", "100px", "background:#1450c8;clip-path:polygon(8px 8px,88px 8px,88px 88px)", "") + &div("62px", "94px", "40px", "40px", "border-radius:20px;background:#c81450", ""));
        dashes: case(drawing("<path d='M20 40H180' stroke='#1450c8' stroke-width='8' stroke-dasharray='20 10'/>"));
        lines_of_an_icon: case("<svg viewBox='0 0 24 24' width='144' height='144' style='position:absolute;left:20px;top:20px' fill='none' stroke='#1450c8' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'><path d='M4 4L20 20M20 4L4 20'/></svg>").curved()
            .like("the canvas doesn't scale lines with the viewBox", drawing("<path d='M44 44L140 140M140 44L44 140' fill='none' stroke='#1450c8' stroke-width='12' stroke-linecap='round'/>"));
        fitted_to_a_corner: case("<svg viewBox='0 0 20 10' preserveAspectRatio='xMaxYMin meet' width='120' height='160' style='position:absolute;left:40px;top:20px;background:#eee'><rect width='20' height='10' fill='#1450c8'/><circle cx='5' cy='5' r='3' fill='#c81450' stroke='#fff'/></svg>").curved()
            .like("the canvas skips preserveAspectRatio", div("40px", "20px", "120px", "160px", "background:#eee", &(div("0", "0", "120px", "60px", "background:#1450c8", "")
                + &div("9px", "9px", "42px", "42px", "box-sizing:border-box;border-radius:21px;background:#c81450;border:6px solid #fff", ""))));
        covering: case("<svg viewBox='0 0 20 10' preserveAspectRatio='xMinYMin slice' width='120' height='160' style='position:absolute;left:40px;top:20px;overflow:hidden'><rect width='20' height='10' fill='#1450c8'/><circle cx='5' cy='5' r='3' fill='#c81450' stroke='#fff'/></svg>").curved()
            .like("the canvas skips preserveAspectRatio", div("40px", "20px", "120px", "160px", "overflow:hidden;background:#1450c8",
                &div("24px", "24px", "112px", "112px", "box-sizing:border-box;border-radius:56px;background:#c81450;border:16px solid #fff", "")));
        stretched: case("<svg viewBox='0 0 20 10' preserveAspectRatio='none' width='120' height='120' style='position:absolute;left:40px;top:40px;background:#eee'><circle cx='10' cy='5' r='5' fill='#1450c8'/></svg>").curved()
            .like("the canvas skips preserveAspectRatio", div("40px", "40px", "120px", "120px", "background:#eee", &div("30px", "0", "60px", "120px", "border-radius:50%;background:#1450c8", "")));
        in_a_round_box: case(icon("viewBox='0 0 24 24'", "box-sizing:border-box;overflow:hidden;border:6px solid #1450c8;border-radius:30px;background:#f0c020", "<rect width='24' height='24' fill='#c81450'/>")).limit(TWICE, 0.25);
        with_a_shadow: case("<svg viewBox='0 0 200 200' width='200' height='200' style='position:absolute;left:0;top:0;filter:drop-shadow(4px 6px 4px rgba(0,0,0,.6))'><circle cx='100' cy='100' r='50' fill='#1450c8'/></svg>").curved()
            .like(CIRCLE, layer_of("border-radius:50px;background:#1450c8;filter:drop-shadow(4px 6px 4px rgba(0,0,0,.6))"));
        markers: case(icon("viewBox='0 0 24 24'", "", "<defs><marker id='m' markerWidth='4' markerHeight='4' refX='2' refY='2'><circle cx='2' cy='2' r='2' fill='#c81450'/></marker></defs><path d='M4 4L20 20' stroke='#1450c8' marker-end='url(#m)'/>")).notes(&["markers"]);
        patterns: case(icon("viewBox='0 0 25 25'", "", "<defs><pattern id='p' width='4' height='4' patternUnits='userSpaceOnUse'><rect width='2' height='2' fill='#c81450'/></pattern></defs><rect width='24' height='24' fill='url(#p)'/>")).curved().notes(&["patterns"]);
        clipped_at_its_root: case(icon("viewBox='0 0 100 100' clip-path='url(#half)'", "", "<defs><clipPath id='half'><rect width='50' height='100'/></clipPath></defs><rect width='100' height='100' fill='#1450c8'/>"));
        clipped_at_its_root_in_its_own_units: case(icon("viewBox='0 0 20 20' clip-path='url(#half)'", "", "<clipPath id='half'><rect x='5' width='10' height='15'/></clipPath><rect width='20' height='20' fill='#1450c8'/>"))
            .like("this says that the clip is measured in the units of the viewBox", div("75px", "50px", "50px", "75px", "background:#1450c8", ""));
        masked_at_its_root: case(icon("viewBox='0 0 50 50' mask='url(#fade)'", "", "<defs><linearGradient id='g'><stop offset='0' stop-color='#fff'/><stop offset='1' stop-color='#fff' stop-opacity='0'/></linearGradient>\
            <mask id='fade' maskUnits='userSpaceOnUse' x='0' y='0' width='50' height='50'><rect width='50' height='50' fill='url(#g)'/></mask></defs><rect width='50' height='50' fill='#1450c8'/>"));
        masked_by_css_at_its_root: case(icon("viewBox='0 0 50 50'", "mask:url(#m)", "<defs><mask id='m' maskUnits='userSpaceOnUse' x='0' y='0' width='50' height='50'><rect width='25' height='50' fill='#fff'/></mask></defs><rect width='50' height='50' fill='#1450c8'/>"));
        masked_by_css_at_its_root_as_css_says: case(icon("viewBox='0 0 50 50'", "mask:url(#m)", "<mask id='m'><rect width='25' height='50' fill='#fff'/><rect x='25' width='10' height='50' fill='#fff' fill-opacity='.5'/></mask><rect width='50' height='50' fill='#1450c8'/>"))
            .like("this says which part the mask leaves", div("50px", "50px", "50px", "100px", "background:#1450c8", "") + &div("100px", "50px", "20px", "100px", "background:rgba(20,80,200,.5)", ""));
        masked_by_css_and_flattened: case(icon("viewBox='0 0 50 50'", "mask:url(#m)", "<defs><mask id='m'><rect width='25' height='50' fill='#fff'/></mask><pattern id='p' width='50' height='50' patternUnits='userSpaceOnUse'><rect width='50' height='50' fill='#1450c8'/></pattern></defs><rect width='50' height='50' fill='url(#p)'/>"))
            .notes(&["patterns"]).like("this says which half the mask leaves", div("50px", "50px", "50px", "100px", "background:#1450c8", ""));
        filtered_at_its_root: case(icon("viewBox='0 0 50 50' filter='url(#soft)'", "", "<filter id='soft' color-interpolation-filters='sRGB'><feGaussianBlur stdDeviation='2'/></filter><rect x='15' y='15' width='20' height='20' fill='#1450c8'/>"));
        clipped_masked_and_filtered_in_a_box_with_effects: case(icon("viewBox='0 0 100 100' clip-path='url(#half)' mask='url(#all)' filter='url(#same)'", "opacity:.5;border-radius:20px;overflow:hidden;background:#f0c020",
            "<defs><clipPath id='half'><rect width='50' height='100'/></clipPath><mask id='all'><rect width='100' height='100' fill='#fff'/></mask><filter id='same'><feOffset dx='0'/></filter></defs><rect width='100' height='100' fill='#1450c8'/>")).curved();
        a_black_shape_used_in_red: case(drawing("<defs><rect id='p' width='20' height='20' fill='black'/></defs><use href='#p' fill='red' transform='translate(40 40) scale(5)'/>"))
            .like("this says that the shape stays black", div("40px", "40px", "100px", "100px", "background:#000", ""));
        shapes_that_say_what_they_would_inherit: case(drawing("<defs><g id='g' stroke='none'><rect width='40' height='40' fill='#000' fill-opacity='1'/><rect x='60' width='40' height='40'/></g>\
            <symbol id='s'><rect width='40' height='40' fill='black'/><rect x='60' width='40' height='40'/></symbol></defs>\
            <use href='#g' x='20' y='20' fill='#c81450' fill-opacity='.5' stroke='#1450c8' stroke-width='6'/><use xlink:href='#s' x='20' y='100' fill='#14a050'/>"))
            .like("this says what each shape inherits from the element that uses it", div("20px", "20px", "40px", "40px", "background:#000", "") + &div("80px", "20px", "40px", "40px", "background:rgba(200,20,80,.5)", "")
                + &div("20px", "100px", "40px", "40px", "background:#000", "") + &div("80px", "100px", "40px", "40px", "background:#14a050", ""));
        a_shape_in_its_place_and_used_again: case(drawing("<rect id='p' x='20' y='20' width='40' height='40' fill='#000'/><g fill='rgba(20,80,200,.5)'><rect id='q' x='20' y='100' width='40' height='40'/><rect id='r' x='140' y='20' width='40' height='40' fill='#000'/></g>\
            <use href='#p' x='60' fill='#c81450'/><use href='#q' x='60' fill='#c81450'/><use href='#r' y='80' fill='#c81450'/>"))
            .like("this says what each shape inherits from the element that uses it", [("20px", "20px", "#000"), ("80px", "20px", "#000"), ("20px", "100px", "rgba(20,80,200,.5)"), ("80px", "100px", "#c81450"), ("140px", "20px", "#000"), ("140px", "100px", "#000")]
                .map(|(left, top, color)| div(left, top, "40px", "40px", &format!("background:{color}"), "")).concat());
        a_see_through_shape_used_see_through: case(drawing("<defs><rect id='p' width='20' height='20' fill='rgba(255,0,0,.5)'/></defs><use href='#p' fill-opacity='.5' transform='translate(20 20) scale(4)'/><use href='#p' transform='translate(120 20) scale(3)'/>"))
            .like("this says that the two multiply", div("20px", "20px", "80px", "80px", "background:rgba(255,0,0,.25)", "") + &div("120px", "20px", "60px", "60px", "background:rgba(255,0,0,.5)", ""));
        a_see_through_shape_used_see_through_on_the_canvas: case(drawing("<defs><rect id='p' width='20' height='20' fill='rgba(255,0,0,.5)'/><g id='q' fill='#1450c880'><rect width='60' height='40'/><rect y='60' width='60' height='40' fill='#f0c020'/></g></defs>\
                <use href='#p' fill-opacity='.5' transform='translate(20 20) scale(2)'/><use href='#p' transform='translate(100 20) scale(2)'/><use href='#q' x='20' y='80' fill-opacity='.4'/><use href='#q' x='100' y='80' fill='rgba(0,0,0,.2)'/>"));
        a_see_through_line_used_see_through: case(drawing("<defs><path id='p' d='M0 0H60' stroke='rgba(255,0,0,.5)' stroke-width='20'/><g id='q' fill='#1450c880'><rect width='60' height='40'/><rect y='60' width='60' height='40' fill='#f0c020'/></g></defs>\
                <use href='#p' x='20' y='40' stroke-opacity='.5'/><use href='#p' x='100' y='40' stroke='#000'/><use href='#q' x='20' y='80' fill-opacity='.4'/><use href='#q' x='100' y='80' fill='rgba(0,0,0,.2)'/>"))
            .like("this says what each shape is", [("20px", "30px", "20px", "rgba(255,0,0,.25)"), ("100px", "30px", "20px", "rgba(255,0,0,.5)"), ("20px", "80px", "40px", "rgba(20,80,200,.2)"), ("20px", "140px", "40px", "rgba(240,192,32,.4)"),
                ("100px", "80px", "40px", "rgba(20,80,200,.5)"), ("100px", "140px", "40px", "#f0c020")].map(|(left, top, height, color)| div(left, top, "60px", height, &format!("background:{color}"), "")).concat());
        a_shape_in_the_text_color_used_in_another: case(drawing("<g fill='currentColor' style='color:#1450c8'><defs><rect id='p' width='40' height='40'/></defs><use href='#p' x='20' y='20'/><use href='#p' x='100' y='20' fill='#c81450'/></g>"));
        lines_that_stay_as_wide: case(icon("viewBox='0 0 20 20' fill='none' stroke='#1450c8' stroke-width='4'", "", "<path vector-effect='non-scaling-stroke' d='M4 4H16'/><path vector-effect='non-scaling-stroke' stroke-dasharray='10 5' stroke-dashoffset='3' d='M0 10H20M10 12V20'/>"));
        lines_that_stay_as_wide_in_a_stretched_chart: case("<svg viewBox='0 0 20 10' preserveAspectRatio='none' width='160' height='160' style='position:absolute;left:20px;top:20px'>\
                <rect vector-effect='non-scaling-stroke' x='2' y='2' width='16' height='6' fill='#f0c020' stroke='#1450c8' stroke-width='6'/></svg>")
            .like("the canvas skips preserveAspectRatio", div("33px", "49px", "134px", "102px", "box-sizing:border-box;border:6px solid #1450c8;background:#f0c020", ""));
        lines_that_stay_as_wide_when_turned: case(drawing("<g transform='rotate(30 100 100) scale(2 1)'><path vector-effect='non-scaling-stroke' d='M30 60H70V140H30z' fill='#f0c020' stroke='#1450c8' stroke-width='8'/></g>"))
            .like("the canvas leaves the corners of lines in inline SVG open", div("56px", "56px", "88px", "88px", "box-sizing:border-box;border:8px solid #1450c8;background:#f0c020;transform:rotate(30deg)", ""))
            .limit("the canvas cuts the tip off a corner that is turned", 0.35);
        lines_that_stay_as_wide_where_no_file_can_say_so: case(drawing("<defs><path id='p' d='M10 10H30M20 20V40' fill='none' stroke='#1450c8' stroke-width='4' stroke-dasharray='8' vector-effect='non-scaling-stroke'/></defs><use href='#p'/><use href='#p' transform='translate(20 40) scale(4 3)'/>"))
            .curved().notes(&["vector-effect"])
            .like("this says how wide the lines are", drawing("<path d='M10 10H30M20 20V40' fill='none' stroke='#1450c8' stroke-width='4' stroke-dasharray='8'/><path d='M60 70H140M100 100V160' fill='none' stroke='#1450c8' stroke-width='4' stroke-dasharray='8'/>"));
        a_line_that_stays_as_wide_as_what_uses_it_says: case(icon("viewBox='0 0 20 20'", "", "<defs><path id='p' d='M2 0H18' stroke='#1450c8' vector-effect='non-scaling-stroke'/></defs>\
                <use href='#p' y='4' stroke-width='6'/><use href='#p' y='10' stroke-width='12'/><g stroke-width='8'><use href='#p' y='16' stroke-dasharray='20 10'/></g>")).notes(&["vector-effect"])
            .like("this says how wide each line is", div("60px", "67px", "80px", "6px", "background:#1450c8", "") + &div("60px", "94px", "80px", "12px", "background:#1450c8", "")
                + &div("60px", "126px", "20px", "8px", "background:#1450c8", "") + &div("90px", "126px", "20px", "8px", "background:#1450c8", "") + &div("120px", "126px", "20px", "8px", "background:#1450c8", ""))
            .limit("resvg smooths the corners of what is in a picture", 0.02);
        a_line_under_its_fill: case(drawing("<rect x='40' y='40' width='120' height='120' fill='#f0c020' stroke='#1450c8' stroke-width='20' paint-order='stroke'/>"))
            .like(ORDER, div("30px", "30px", "140px", "140px", "background:#1450c8", "") + &div("40px", "40px", "120px", "120px", "background:#f0c020", ""));
        lines_under_fills_with_all_that_a_group_has: case(drawing("<defs><clipPath id='c'><rect x='20' y='20' width='130' height='160'/></clipPath></defs><g paint-order='stroke fill'>\
                <rect x='40' y='40' width='120' height='60' fill='#f0c020' stroke='#1450c8' stroke-width='20' opacity='.5' clip-path='url(#c)'/><rect x='40' y='120' width='40' height='40' fill='#c81450' stroke='#1450c8' stroke-width='20' paint-order='normal'/></g>"));
        a_line_under_the_fill_of_a_shape_used_twice: case(drawing("<defs><rect id='p' width='40' height='40' paint-order='stroke' fill='#f0c020' stroke-width='10'/></defs><use href='#p' x='20' y='20' stroke='#1450c8'/><use href='#p' x='120' y='20' stroke='#c81450'/>"));
        a_line_under_fills_where_no_file_can_say_so: case(drawing("<defs><rect id='p' width='40' height='40'/></defs><use href='#p' x='20' y='20' fill='#f0c020' stroke='#1450c8' stroke-width='10' paint-order='stroke'/>")).curved().notes(&["paint-order"]);
        a_line_as_wide_as_ever_under_its_fill: case(icon("viewBox='0 0 20 40' preserveAspectRatio='none'", "", "<rect x='4' y='8' width='12' height='24' fill='#f0c020' stroke='#1450c8' stroke-width='16' vector-effect='non-scaling-stroke' paint-order='stroke'/>"))
            .like(ORDER, div("62px", "62px", "76px", "76px", "background:#1450c8", "") + &div("70px", "70px", "60px", "60px", "background:#f0c020", ""));
        moved_about_a_point_of_its_own: case(drawing("<rect x='80' y='40' width='60' height='20' fill='#1450c8' transform='rotate(90)' transform-origin='80 40'/><rect x='100' y='100' width='20' height='20' fill='#c81450' transform='scale(2)' transform-origin='center'/>"))
            .like("the canvas skips transform-origin", div("60px", "40px", "20px", "60px", "background:#1450c8", "") + &div("100px", "100px", "40px", "40px", "background:#c81450", ""));
        a_mask_by_alpha: case(drawing("<mask id='m' mask-type='alpha' maskUnits='userSpaceOnUse' x='0' y='0' width='200' height='200'><rect x='40' y='40' width='60' height='100' fill='#000'/></mask><rect x='20' y='20' width='160' height='160' fill='#1450c8' mask='url(#m)'/>")).curved().notes(&["mask-type"]);
        names_no_svg_has: case(drawing("<g inkscape:label='Layer' p-id='7' enable-background='new' data-x='1' lang='en' xml:lang='en' tabindex='0' focusable='false' version='2' xmlns:a='b' font-variant='normal'><rect x='40' y='40' width='100' height='100' fill='#1450c8' sketch:type='x' mix-blend-mode='normal' crossorigin='a'/></g>"));
        letters: case("<svg viewBox='0 0 200 200' width='200' height='200' style='position:absolute;left:0;top:0;font-family:Inter'><text x='20' y='60' font-size='40' fill='#1450c8' font-weight='600'>Plain</text>\
            <text x='180' y='110' text-anchor='end' font-size='30'>end <tspan fill='#c81450'>span</tspan></text><text x='100' y='160' text-anchor='middle' font-size='30'>middle</text></svg>").letters();
    }
}

/// `mask:url(#m)` on an inline SVG cuts its whole box, as any mask does: background and border too.
/// What should be left is worked out here pixel by pixel, so neither renderer vouches for the other.
mod masked_boxes {
    use super::*;

    const RED: [u8; 3] = [255, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const GREEN: [u8; 3] = [0, 128, 0];
    /// The box of the SVG in the square, with a border of 4 points.
    const BOX: [f32; 4] = [30.0, 50.0, 120.0, 120.0];

    fn holds([x, y, w, h]: [f32; 4], px: f32, py: f32) -> bool {
        px > x && px < x + w && py > y && py < y + h
    }

    /// `color` in the middle of each pixel of the square, measured from the corner of `within`, and
    /// white where there is none.
    fn by_hand([left, top, ..]: [f32; 4], color: impl Fn(f32, f32) -> Option<[u8; 3]>) -> Picture {
        let side = (200.0 * SCALE) as u32;
        let at = |k: u32| (k as f32 + 0.5) / SCALE;
        let rgb = (0..side).flat_map(|y| (0..side).map(move |x| (x, y))).map(|(x, y)| color(at(x) - left, at(y) - top).unwrap_or([255; 3])).collect();
        Picture { width: side, height: side, rgb }
    }

    /// What is wrong with the canvas and with the file, each next to the picture made by hand.
    fn wrongs(name: &str, case: &Case, wanted: &Picture) -> Vec<String> {
        let svg = case.file();
        let saved = |who: &str, seen: &Picture| seen.save(&format!("masked-{who}-{}", name.replace(' ', "-"))).display().to_string();
        let file = case.wrong(wanted, &svg).map(|wrong| format!("{name}, the file: {wrong}, {}", saved("file", &drawn(&svg)[1])));
        let canvas = case.canvas().and_then(|canvas| {
            assert_eq!((canvas.width, canvas.height), (wanted.width, wanted.height), "{name}: the sizes differ");
            let differs = |a: &[u8; 3], b: &[u8; 3]| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > NEAR);
            let wrong: Vec<usize> = (0..canvas.rgb.len()).filter(|&i| differs(&canvas.rgb[i], &wanted.rgb[i])).collect();
            let first = *wrong.first()?;
            let at = (first as u32 % canvas.width, first as u32 / canvas.width);
            Some(format!("{name}, the canvas: {} pixels, the first at {at:?}: {:?} and not {:?}, {}", wrong.len(), canvas.rgb[first], wanted.rgb[first], saved("canvas", &canvas)))
        });
        file.into_iter().chain(canvas).collect()
    }

    #[track_caller]
    fn assert_right(wrongs: Vec<String>) {
        assert!(wrongs.is_empty(), "{wrongs:#?}");
    }

    /// An SVG in [`BOX`], red with a blue border.
    fn boxed(attributes: &str, mask: &str, inside: &str) -> Case {
        let [x, y, w, h] = BOX;
        case(format!("<svg {attributes} style='position:absolute;box-sizing:border-box;left:{x}px;top:{y}px;width:{w}px;height:{h}px;background:red;border:4px solid blue;mask:{mask}'>{inside}</svg>"))
    }

    /// The parts `kept` of [`BOX`], with `art` in green on it.
    fn kept(kept: &[[f32; 4]], art: [f32; 4]) -> Picture {
        let [_, _, w, h] = BOX;
        by_hand(BOX, |x, y| match kept.iter().any(|part| holds(*part, x, y)) {
            false => None,
            true if holds(art, x, y) => Some(GREEN),
            true if holds([4.0, 4.0, w - 8.0, h - 8.0], x, y) => Some(RED),
            true => Some(BLUE),
        })
    }

    #[test]
    fn a_mask_cuts_the_background_of_an_svg_with_nothing_else_in_it() {
        let svg = r##"<svg style="width:100px;height:100px;background:red;mask:url(#m)" viewBox="0 0 100 100"><defs><mask id="m"><rect width="50" height="100" fill="white"/></mask></defs></svg>"##;
        let wanted = by_hand([0.0; 4], |x, y| holds([0.0, 0.0, 50.0, 100.0], x, y).then_some(RED));
        assert_right(wrongs("only a background", &case(svg), &wanted));
    }

    #[test]
    fn a_mask_cuts_the_whole_box_in_the_units_of_the_view_box() {
        const NOTHING: [f32; 4] = [0.0; 4];
        let left = [[0.0, 0.0, 60.0, 120.0]];
        let mask = |rect: &str| format!("<defs><mask id='m'><rect {rect} fill='white'/></mask></defs>");
        let art = "<rect x='4' y='2' width='12' height='6' fill='green'/>";
        let mut wrong = Vec::new();
        for (name, attributes, css, inside, parts, drawn) in [
            ("one unit to a point", "viewBox='0 0 120 120'", "url(#m)", mask("width='60' height='120'") + "<rect x='20' y='30' width='80' height='40' fill='green'/>", &left[..], [20.0, 30.0, 80.0, 40.0]),
            ("no view box", "", "url(#m)", mask("width='60' height='120'"), &left, NOTHING),
            // Six points to a unit, with room for five units above and below the view.
            ("a wide view", "viewBox='0 0 20 10'", "url(#m)", mask("y='-5' width='10' height='20'") + art, &left, [24.0, 42.0, 72.0, 36.0]),
            ("only what is in the view", "viewBox='0 0 20 10'", "url(#m)", mask("width='10' height='10'") + art, &[[0.0, 30.0, 60.0, 60.0]], [24.0, 42.0, 72.0, 36.0]),
            ("a view from elsewhere", "viewBox='10 20 40 40'", "url(#m)", mask("x='10' y='20' width='20' height='40'") + "<rect x='20' y='30' width='20' height='20' fill='green'/>", &left, [30.0, 30.0, 60.0, 60.0]),
            ("a stretched view", "viewBox='0 0 10 40' preserveAspectRatio='none'", "url(#m)", mask("width='5' height='40'"), &left, NOTHING),
            ("a view that covers the box", "viewBox='0 0 20 10' preserveAspectRatio='xMinYMin slice'", "url(#m)", mask("width='5' height='10'"), &left, NOTHING),
            ("shares of the view", "viewBox='0 0 20 20'", "url(#m)", mask("width='50%' height='100%'"), &left, NOTHING),
            ("shares of the box", "viewBox='0 0 20 10'", "url(#m)", "<mask id='m' maskContentUnits='objectBoundingBox'><rect width='.5' height='1' fill='white'/></mask>".to_owned(), &left, NOTHING),
            ("shapes from elsewhere in it", "viewBox='0 0 20 20'", "url(#m)", "<defs><rect id='r' width='10' height='20' fill='white'/></defs><g><mask id='m'><use href='#r'/></mask></g>".to_owned(), &left, NOTHING),
            ("an icon without fills", "viewBox='0 0 20 20' fill='none' stroke='green'", "url(#m)", mask("width='10' height='20' stroke='none'"), &left, NOTHING),
            ("instead of its attribute", "viewBox='0 0 20 20' mask='url(#n)'", "url(#m)", mask("width='10' height='20'") + "<mask id='n'><rect width='20' height='5' fill='white'/></mask><rect x='5' y='5' width='10' height='10' fill='green'/>", &left, [30.0, 30.0, 60.0, 60.0]),
            // CSS places and repeats pictures and gradients, and no mask that is an element.
            ("placed as a picture would be", "viewBox='0 0 20 20'", "url(#m) 10px 10px/20px 20px no-repeat", mask("width='10' height='20'"), &left, NOTHING),
            ("two of them", "viewBox='0 0 20 20'", "url(#m),url(#n)", mask("width='5' height='20'") + "<mask id='n'><rect x='5' width='5' height='20' fill='white'/></mask>", &left, NOTHING),
            ("one and a gradient", "viewBox='0 0 20 20'", "url(#m),linear-gradient(#000,#000) 90px 0/30px 120px no-repeat", mask("width='10' height='20'"), &[left[0], [90.0, 0.0, 30.0, 120.0]], NOTHING),
        ] {
            wrong.extend(wrongs(name, &boxed(attributes, css, &inside), &kept(parts, drawn)));
        }
        let pattern = "<defs><mask id='m'><rect width='10' height='20' fill='white'/></mask><pattern id='p' width='20' height='20' patternUnits='userSpaceOnUse'><rect width='20' height='20' fill='green'/></pattern></defs><rect x='5' y='5' width='10' height='10' fill='url(#p)'/>";
        wrong.extend(wrongs("flattened to a picture", &boxed("viewBox='0 0 20 20'", "url(#m)", pattern).notes(&["patterns"]), &kept(&left, [30.0, 30.0, 60.0, 60.0])));
        assert_right(wrong);
    }

    /// The mask comes after a filter and a clip and before the opacity of the same box.
    #[test]
    fn a_mask_cuts_a_box_with_other_effects() {
        let svg = "<svg viewBox='0 0 20 10' style='position:absolute;left:30px;top:50px;width:120px;height:120px;background:red;filter:invert(1);clip-path:inset(0 0 50% 0);opacity:.5;mask:url(#m)'>\
            <mask id='m'><rect y='-5' width='10' height='20' fill='white'/></mask></svg>";
        assert_right(wrongs("with effects", &case(svg), &by_hand(BOX, |x, y| holds([0.0, 0.0, 60.0, 60.0], x, y).then_some([128, 255, 255]))));
    }
}

mod letters {
    use super::*;

    /// An outline, layers of color and a picture, each with `background` in its shape.
    fn pictured(background: &str) -> Case {
        glyphs();
        text(format!("font:40px/60px Sheet Test Glyphs;color:transparent;background:{background};background-clip:text;-webkit-background-clip:text"), "abc")
    }

    alike! {
        lines: text("font:600 22px/28px Inter", "Hamburg office fjord 123");
        centered: text("font:18px/28px Inter;text-align:center", "Centred lines of text here");
        justified: text("font:18px/28px Inter;text-align:justify", "Justified lines of text go here to fill");
        cut_off: text("font:18px/24px Inter;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden", "A long text that is cut off after two lines with an ellipsis at its end");
        cut_off_in_one_line: text("font:22px/28px Inter;white-space:nowrap;text-overflow:ellipsis;overflow:hidden", "A line that goes on and on");
        right_to_left: text("font:22px/28px Inter;direction:rtl;text-indent:20px", "שלום abc עולם");
        spans: text("font:22px/28px Inter;color:rgba(20,80,200,.5);text-indent:20px;letter-spacing:1px", "Ham <strong style='color:#c81450'>bold</strong> <em>slant</em> <u>under</u> end");
        spaced: text("font:20px/28px Inter;word-spacing:9px;letter-spacing:-.5px;font-feature-settings:\"tnum\"", "One 111 two 222 and more");
        lines_under_and_through: text("font:22px/36px Inter", "<span style='text-decoration:underline wavy #c81450 2px'>wavy</span> <span style='text-decoration:underline dotted #1450c8 3px'>dots</span> \
            <span style='text-decoration:line-through'>gone</span> <span style='text-decoration:underline double'>two</span>");
        with_shadows: text("font:700 40px/48px Inter;text-shadow:3px 4px 4px #cc0000,-3px 0 0 #ffaaaa", "Shade");
        with_shadows_and_a_line: text("font:700 32px/48px Inter;text-shadow:4px 5px 2px #cc0000", "In <span style='text-decoration:underline 3px #1450c8'>line</span>");
        // Only the letters and the lines through them cast shadows.
        with_shadows_and_a_box: text("font:700 28px/60px Inter;text-shadow:3px 24px 2px #cc0000", "A <span style='background:#f0c020;padding:2px 6px;border-radius:5px;border:2px solid #1450c8'>box</span>");
        with_shadows_and_a_box_with_a_gradient: text("font:700 28px/60px Inter;text-shadow:3px 8px 2px #cc0000", "A <span style='background:linear-gradient(90deg,#f0c020,#80c0ff);padding:2px 6px;border:2px solid #1450c8'>box</span>");
        with_shadows_and_a_stroke: text("font:700 40px/48px Inter;-webkit-text-stroke:3px #000;text-shadow:6px 8px 0 #cc0000", "Cool");
        with_shadows_and_a_gradient: text("font:700 40px/48px Inter;color:rgba(0,0,0,.3);background:linear-gradient(90deg,#f0c020,#80c0ff);background-clip:text;-webkit-background-clip:text;text-shadow:4px 6px 0 #cc0000", "Shade");
        with_shadows_and_a_box_down: Case { text: Some(Text::Down), ..text("left:60px;width:44px;font:22px/44px Inter;writing-mode:vertical-rl;text-shadow:12px 3px 1px #cc0000", "Up <span style='background:linear-gradient(#f0c020,#80c0ff);padding:8px 4px;border-radius:8px;border:2px solid #1450c8'>down</span>") };
        filled_with_a_gradient: text("font:700 40px/48px Inter;color:transparent;background:linear-gradient(90deg,#c81450,#1450c8);background-clip:text;-webkit-background-clip:text", "Shade");
        filled_over_a_background: text("font:700 40px/48px Inter;color:transparent;background:linear-gradient(90deg,#c81450,#1450c8),linear-gradient(#f0e0a0,#e0f0ff);background-clip:text,border-box;-webkit-background-clip:text,border-box", "Shade");
        filled_over_a_color: text("font:700 40px/48px Inter;color:transparent;background:linear-gradient(90deg,#c81450,#1450c8) text,#f0e0a0", "Shade");
        filled_under_a_background: text("font:700 40px/48px Inter;color:transparent;background:linear-gradient(90deg,rgba(240,192,32,.6),rgba(240,192,32,.2)),linear-gradient(#c81450,#1450c8);background-clip:border-box,text;-webkit-background-clip:border-box,text", "Shade").notes(&["Blended"]);
        filled_with_a_blend: text("font:700 40px/48px Inter;color:transparent;background:linear-gradient(90deg,#f0c020,#1450c8),#c81450;background-blend-mode:multiply;background-clip:text;-webkit-background-clip:text", "Shade").notes(&["Blended"]);
        tiled_in_letters_that_are_pictures: pictured("linear-gradient(45deg,#c81450,#1450c8) 0 0/20px 20px");
        blended_in_letters_that_are_pictures: pictured("linear-gradient(90deg,#f0c020,#1450c8),linear-gradient(#c81450,#c81450);background-blend-mode:multiply").notes(&["Blended"]);
        with_a_stroke: text("font:700 40px/48px Inter;-webkit-text-stroke:3px #000", "Cool");
        only_a_stroke: text("font:700 40px/48px Inter;color:transparent;-webkit-text-stroke:3px #000", "Cool").limit("the canvas draws lines around the thicker letters it draws", 0.6);
        in_a_box: text("font:18px/32px Inter", "some <code style='background:#f0c020;padding:2px 6px;border-radius:5px;border:1px solid #1450c8'>code</code> in it");
        in_a_box_with_oval_corners: text("font:20px/36px Inter", "an <span style='background:#f0c020;padding:4px 14px;border-radius:14px/7px;border:2px solid #1450c8'>oval</span> box");
        in_a_box_with_a_gradient: text("font:20px/36px Inter", "in <span style='background:linear-gradient(90deg,#f0c020,#80c0ff);padding:4px 10px;border-radius:9px;border:2px solid #1450c8'>shades</span>");
        in_a_box_over_two_lines: text("font:20px/40px Inter", "It <span style='background:linear-gradient(90deg,#f0c020,#80c0ff);padding:3px 10px;border-radius:12px/6px;border:2px solid #1450c8'>goes on and on here</span> on");
        in_a_box_in_a_box: text("font:20px/44px Inter", "<span style='background:linear-gradient(#f0e0a0,#ffd0d0);padding:6px 10px;border:2px solid #c81450'>out <span style='background:#fff;padding:1px 6px;border:1px solid #1450c8'>in</span> out</span>");
        some_filled_with_a_gradient: text("font:700 30px/40px Inter", "In <span style='color:transparent;background:linear-gradient(90deg,#c81450,#1450c8);background-clip:text;-webkit-background-clip:text'>many shades</span>");
        some_filled_in_a_box: text("font:700 30px/44px Inter", "In <span style='color:transparent;padding:2px 8px;border:2px solid #1450c8;border-radius:10px;background:linear-gradient(90deg,#c81450,#1450c8),linear-gradient(#f0e0a0,#e0f0ff);background-clip:text,border-box;-webkit-background-clip:text,border-box'>one</span>");
        // Other letters stand between the two parts of it.
        some_filled_in_two_places: text("font:700 26px/40px Inter;direction:rtl", "<span style='color:transparent;background:linear-gradient(90deg,#c81450,#1450c8);background-clip:text;-webkit-background-clip:text'>שלום ab</span> cd");
        down_in_a_box: Case { text: Some(Text::Down), ..text("left:60px;width:44px;font:22px/44px Inter;writing-mode:vertical-rl", "Up <span style='background:linear-gradient(#f0c020,#80c0ff);padding:8px 4px;border-radius:8px;border:2px solid #1450c8'>down</span>") };
        pictures_of_faces: text("font:40px/48px Inter", "😀 a");
        turned: text("font:600 30px/40px Inter;transform:rotate(12deg)", "Turned");
        down: Case { text: Some(Text::Down), ..text("left:60px;width:28px;font:22px/28px Inter;writing-mode:vertical-rl", "Vertical") };
        in_the_middle_of_a_button: case("<div style='position:absolute;left:20px;top:20px;width:160px;height:41px;display:flex;align-items:center;justify-content:center;border-radius:8px;background:#f0c020;font:18px/1.45 Inter'>Send it</div>").letters();
        moved_by_part_of_a_pixel: text("font:22px/28px Inter;transform:translate(.3px,0)", "Hamburg");
        in_a_field: case("<input value='Typed in' style='position:absolute;left:20px;top:20px;width:160px;height:50px;box-sizing:border-box;padding:0 10px;border:2px solid #1450c8;font:22px Inter'>").letters();
    }
}

/// Files that are wrong in one place, each of which a comparison has to notice.
mod caught {
    use super::*;

    /// Breaks the file of `case` by putting `wrong` in place of the first `right`.
    #[track_caller]
    fn caught(case: Case, right: &str, wrong: &str) {
        let svg = case.file();
        let Some(canvas) = case.canvas() else { return };
        assert_eq!(case.wrong(&canvas, &svg), None, "it was right before");
        assert!(svg.contains(right), "no {right} in {svg}");
        assert!(case.wrong(&canvas, &svg.replacen(right, wrong, 1)).is_some(), "nobody noticed {wrong} for {right}");
    }

    macro_rules! caught {
        ($($name:ident: $case:expr, $right:expr => $wrong:expr;)*) => { $(#[test] fn $name() { caught($case, $right, $wrong); })* };
    }

    fn round() -> Case {
        framed("border:4px solid #1450c8;border-radius:16px;background:#f0c020").curved()
    }

    fn shadow() -> Case {
        layer("background:rgba(240,192,32,.4);border-radius:12px;box-shadow:0 8px 24px rgba(0,0,0,.5)")
    }

    fn ramp() -> Case {
        layer("background:linear-gradient(90deg,#f0c020,#1450c8)")
    }

    fn turned() -> Case {
        layer("background:#f0c020;transform:rotate(20deg)").curved()
    }

    fn words() -> Case {
        text("font:600 22px/28px Inter", "Hamburg office fjord 123")
    }

    caught! {
        a_color_ten_shades_off: layer("background:#f0c020"), "#f0c020" => "#f0b620";
        a_wider_border: round(), r#"stroke-width="4""# => r#"stroke-width="4.5""#;
        a_border_in_its_place_but_not_its_radius: round(), r#"rx="14" ry="14""# => r#"rx="16" ry="16""#;
        a_radius_a_point_smaller: round(), r#"rx="14" ry="14""# => r#"rx="13" ry="13""#;
        a_box_half_a_pixel_to_the_side: round(), r#"x="42""# => r#"x="42.25""#;
        a_ring_without_its_hole: framed("border:12px solid #1450c8;border-radius:3px;background:#f0c020"), "evenodd" => "nonzero";
        dashes_a_little_longer: framed("border:4px dashed #1450c8;background:#f0c020"), r#"stroke-dasharray="8 "# => r#"stroke-dasharray="8.5 "#;
        dashes_that_start_later: framed("border:4px dashed #1450c8;background:#f0c020"), "stroke-dasharray" => r#"stroke-dashoffset="1" stroke-dasharray"#;
        a_shadow_with_half_the_blur: shadow(), r#"stdDeviation="12""# => r#"stdDeviation="6""#;
        a_shadow_that_shines_through: shadow(), r##"clip-path="url(#__sh_cutout2)""## => "";
        a_shadow_a_point_too_high: layer("background:#f0c020;box-shadow:0 6px 4px rgba(0,0,0,.6)"), r#"y="56""# => r#"y="55""#;
        a_fainter_shadow: shadow(), r##"fill="#000000" fill-opacity="0.5""## => r##"fill="#000000" fill-opacity="0.4""##;
        shadows_in_the_wrong_order: layer("background:#f0c020;box-shadow:0 0 0 4px #c81450,0 0 0 10px #1450c8"), "#1450c8" => "#c81450";
        a_filter_with_half_the_blur: layer("background:#1450c8;border-radius:12px;filter:blur(6px)"), r#"stdDeviation="6""# => r#"stdDeviation="3""#;
        a_filter_in_linear_light: layer("background:linear-gradient(90deg,#f0c020,#1450c8);filter:sepia(.5) saturate(2)"), r#"color-interpolation-filters="sRGB""# => r#"color-interpolation-filters="linearRGB""#;
        a_gradient_that_ends_early: ramp(), r#"x2="150""# => r#"x2="140""#;
        a_gradient_with_the_wrong_end: ramp(), "#1450c8" => "#1450b0";
        a_gradient_that_mixes_color_and_opacity_apart: layer("background:linear-gradient(90deg,#c81450,rgba(20,80,200,0))"), r##"stop-color="#c81450" stop-opacity="0""## => r##"stop-color="#1450c8" stop-opacity="0""##;
        a_layer_a_degree_off: turned(), r#"<rect transform="matrix(0.9396926 0.342"# => r#"<rect transform="matrix(0.9396926 0.352"#;
        content_that_isnt_cut_off: case(div("50px", "50px", "100px", "100px", "box-sizing:border-box;overflow:hidden;background:#f0c020;border:8px solid rgba(20,80,200,.5)",
            &div("-20px", "40px", "140px", "80px", "background:#c81450", ""))), r#"<rect x="58" y="58" width="84" height="84"/>"# => r#"<rect x="50" y="50" width="100" height="100"/>"#;
        a_mask_of_the_wrong_color: layer("background:#1450c8;mask-image:linear-gradient(90deg,#000,transparent)"), r##"stop-color="#ffffff""## => r##"stop-color="#000000""##;
        a_picture_out_of_place: case(format!("<img src='{}' style='position:absolute;left:50px;top:50px;width:100px;height:100px;object-fit:contain'>", photo())), r#"y="75""# => r#"y="70""#;
        a_color_that_lost_its_opacity: case("<svg viewBox='0 0 200 200' width='200' height='200' style='position:absolute;left:0;top:0;color:rgba(20,80,200,.5)'><rect x='60' y='100' width='40' height='60' fill='currentColor'/></svg>"),
            r#"fill-opacity="0.5""# => "";
        a_group_a_shade_fainter: case(div("50px", "50px", "100px", "100px", "opacity:.5;background:#f0c020", &div("30px", "30px", "100px", "30px", "background:#1450c8", ""))), r#"opacity="0.5""# => r#"opacity="0.45""#;
        layers_in_the_wrong_order: case(div("30px", "30px", "80px", "80px", "background:#1450c8;z-index:3", "") + &div("60px", "60px", "80px", "80px", "background:#c81450;z-index:1", "")),
            r##"<rect id="div_2" x="60" y="60" width="80" height="80" fill="#c81450"/>"## => "";
        text_a_pixel_too_low: words(), "<path d=" => r#"<path transform="translate(0 .5)" d="#;
        text_a_pixel_too_far_right: words(), "<path d=" => r#"<path transform="translate(1 0)" d="#;
        text_of_another_size: words(), "<path d=" => r#"<path transform="matrix(1.02 0 0 1.02 -.4 -.4)" d="#;
    }

    #[test]
    fn a_letter_for_another() {
        let case = text("font:600 22px/28px Inter", "Hamburg");
        let Some(canvas) = case.canvas() else { return };
        assert_eq!(case.wrong(&canvas, &case.file()), None);
        for other in ["Hambung", "Homburg", "Hambur", "Hamburg."] {
            let file = text("font:600 22px/28px Inter", other).file();
            assert!(case.wrong(&canvas, &file).is_some(), "nobody noticed {other}");
        }
    }
}
