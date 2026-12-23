//! CSS colours, as straight (non-premultiplied) sRGB with alpha in 0..=1.

use crate::paint::{HueArc, Space};
use crate::tokens::{function, split_top, split_ws};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const TRANSPARENT: Rgba = Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    pub const BLACK: Rgba = Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
    pub const WHITE: Rgba = Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };

    pub fn rgb8(r: u8, g: u8, b: u8) -> Rgba {
        Rgba { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a: 1.0 }
    }
    pub fn with_alpha(self, a: f32) -> Rgba {
        Rgba { a: a.clamp(0.0, 1.0), ..self }
    }
    pub fn is_visible(&self) -> bool {
        self.a > 0.001
    }
    /// The same color with its channels proportional to light.
    pub(crate) fn to_linear(self) -> Rgba {
        let linear = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        Rgba { r: linear(self.r), g: linear(self.g), b: linear(self.b), a: self.a }
    }
    /// Undoes [`Rgba::to_linear`].
    pub(crate) fn to_encoded(self) -> Rgba {
        Rgba { r: encoded(self.r), g: encoded(self.g), b: encoded(self.b), a: self.a }
    }
    /// Lightness, green–red and blue–yellow in OKLab.
    pub fn to_oklab(self) -> [f32; 3] {
        let Rgba { r, g, b, .. } = self.to_linear();
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        ]
    }
    /// This color `t` of the way to `other`, faded colors counting for less, as CSS mixes them.
    pub fn mix(self, other: Rgba, t: f32, oklab: bool) -> Rgba {
        let a = self.a + (other.a - self.a) * t;
        if a <= 0.0 {
            return Rgba { a: 0.0, ..if t < 0.5 { self } else { other } };
        }
        let blend = |x: [f32; 3], y: [f32; 3]| [0, 1, 2].map(|i| (x[i] * self.a * (1.0 - t) + y[i] * other.a * t) / a);
        if oklab {
            return Self::from_oklab(blend(self.to_oklab(), other.to_oklab()), a);
        }
        let [r, g, b] = blend([self.r, self.g, self.b], [other.r, other.g, other.b]);
        Rgba { r, g, b, a }
    }
    pub fn from_oklab([l, a, b]: [f32; 3], alpha: f32) -> Rgba {
        let (r, g, b) = oklab_to_rgb(l, a, b);
        Rgba { r, g, b, a: alpha }
    }
    /// Lightness, green–red and blue–yellow in CIE Lab, whose white is D50.
    pub(crate) fn to_lab(self) -> [f32; 3] {
        let Rgba { r, g, b, .. } = self.to_linear();
        let f = |v: f32| if v > LAB_E { v.cbrt() } else { (LAB_K * v + 16.0) / 116.0 };
        let x = f((0.436_074_7 * r + 0.385_064_9 * g + 0.143_080_4 * b) / D50[0]);
        let y = f((0.222_504_5 * r + 0.716_878_6 * g + 0.060_616_9 * b) / D50[1]);
        let z = f((0.013_932_2 * r + 0.097_104_5 * g + 0.714_173_3 * b) / D50[2]);
        [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
    }
    pub(crate) fn from_lab([l, a, b]: [f32; 3], alpha: f32) -> Rgba {
        let f = |v: f32| if v * v * v > LAB_E { v * v * v } else { (116.0 * v - 16.0) / LAB_K };
        let y = (l + 16.0) / 116.0;
        let [x, y, z] = [f(y + a / 500.0) * D50[0], f(y) * D50[1], f(y - b / 200.0) * D50[2]];
        Rgba {
            r: 3.133_856_1 * x - 1.616_866_7 * y - 0.490_614_6 * z,
            g: -0.978_768_4 * x + 1.916_141_5 * y + 0.033_454 * z,
            b: 0.071_945_3 * x - 0.228_991_4 * y + 1.405_242_7 * z,
            a: alpha,
        }.to_encoded()
    }
    pub fn to_hex(self) -> String {
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        if self.a >= 0.999 {
            format!("#{:02x}{:02x}{:02x}", c(self.r), c(self.g), c(self.b))
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", c(self.r), c(self.g), c(self.b), c(self.a))
        }
    }
}

const D50: [f32; 3] = [0.964_22, 1.0, 0.825_21];
/// Where CIE Lab turns from a line into a cube root, and how steep that line is.
const LAB_E: f32 = 216.0 / 24_389.0;
const LAB_K: f32 = 24_389.0 / 27.0;

/// What a colour value resolves to before `currentColor` is known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColorValue {
    Rgba(Rgba),
    Current,
}

impl ColorValue {
    pub fn resolve(self, current: Rgba) -> Rgba {
        match self {
            ColorValue::Rgba(c) => c,
            ColorValue::Current => current,
        }
    }
}

fn channel(s: &str, scale: f32) -> Option<f32> {
    let s = s.trim();
    if let Some(p) = s.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|v| v / 100.0);
    }
    if s == "none" {
        return Some(0.0);
    }
    s.parse::<f32>().ok().map(|v| v / scale)
}

fn alpha(s: Option<&str>) -> Option<f32> {
    match s {
        None => Some(1.0),
        Some(a) => channel(a, 1.0).map(|v| v.clamp(0.0, 1.0)),
    }
}

/// Arguments in either the legacy comma form or the modern `a b c / alpha` form.
fn args(body: &str) -> Vec<String> {
    let body = body.replace('/', " / ");
    let parts: Vec<String> = if body.contains(',') {
        body.split(',').map(|p| p.trim().to_owned()).collect()
    } else {
        split_ws(&body).into_iter().map(str::to_owned).collect()
    };
    parts.into_iter().filter(|p| p != "/" && !p.is_empty()).collect()
}

fn hue(s: &str) -> Option<f32> {
    let s = s.trim();
    if let Some(v) = s.strip_suffix("deg") {
        return v.parse().ok();
    }
    if let Some(v) = s.strip_suffix("turn") {
        return v.parse::<f32>().ok().map(|t| t * 360.0);
    }
    if let Some(v) = s.strip_suffix("rad") {
        return v.parse::<f32>().ok().map(f32::to_degrees);
    }
    s.parse().ok()
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let h = h.rem_euclid(360.0) / 360.0;
    let f = |n: f32| {
        let k = (n + h * 12.0) % 12.0;
        let a = s * l.min(1.0 - l);
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    (f(0.0), f(8.0), f(4.0))
}

fn oklch_to_rgb(l: f32, c: f32, h: f32) -> (f32, f32, f32) {
    oklab_to_rgb(l, c * h.to_radians().cos(), c * h.to_radians().sin())
}

fn encoded(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.003_130_8 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
}

fn oklab_to_rgb(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    let lin = (
        4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3,
        -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3,
        -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3,
    );
    (encoded(lin.0), encoded(lin.1), encoded(lin.2))
}

/// `color-mix(in oklab, red 40%, transparent)`. `None` for a space Sheet doesn't mix in.
fn color_mix(body: &str) -> Option<Rgba> {
    let parts = split_top(body, ',');
    let [space, first, second] = parts.as_slice() else { return None };
    let space = match split_ws(space)[..] {
        ["in", name] => Space::parse(name, None)?,
        ["in", name @ ("lch" | "oklch"), arc, "hue"] => Space::parse(name, Some(HueArc::parse(arc)?))?,
        _ => return None,
    };
    let side = |part: &str| {
        let words = split_ws(part);
        let share = words.iter().find_map(|w| w.strip_suffix('%')?.parse::<f32>().ok()).map(|p| (p / 100.0).clamp(0.0, 1.0));
        let color = words.iter().find(|w| !w.ends_with('%')).and_then(|w| parse_color(w))?;
        let ColorValue::Rgba(color) = color else { return None };
        Some((color, share))
    };
    let ((a, p), (b, q)) = (side(first)?, side(second)?);
    let (p, q) = match (p, q) {
        (None, None) => (0.5, 0.5),
        (Some(p), None) => (p, 1.0 - p),
        (None, Some(q)) => (1.0 - q, q),
        (Some(p), Some(q)) => (p, q),
    };
    let sum = p + q;
    if sum <= 0.0 {
        return None;
    }
    let mixed = space.mix(a, b, q / sum);
    Some(mixed.with_alpha(mixed.a * sum.min(1.0)))
}

pub fn parse_color(s: &str) -> Option<ColorValue> {
    let s = s.trim();
    let lower = s.to_ascii_lowercase();
    if lower == "currentcolor" {
        return Some(ColorValue::Current);
    }
    if lower == "transparent" {
        return Some(ColorValue::Rgba(Rgba::TRANSPARENT));
    }
    if let Some(hex) = lower.strip_prefix('#') {
        return parse_hex(hex).map(ColorValue::Rgba);
    }
    if let Some((name, body)) = function(&lower) {
        if name == "color-mix" {
            return color_mix(body).map(ColorValue::Rgba);
        }
        let a = args(body);
        let get = |i: usize| a.get(i).map(String::as_str);
        let rgba = match name.as_str() {
            "rgb" | "rgba" => {
                let (r, g, b) = (channel(get(0)?, 255.0)?, channel(get(1)?, 255.0)?, channel(get(2)?, 255.0)?);
                Rgba { r, g, b, a: alpha(get(3))? }
            }
            "hsl" | "hsla" => {
                let (h, sat, l) = (hue(get(0)?)?, channel(get(1)?, 100.0)?, channel(get(2)?, 100.0)?);
                let (r, g, b) = hsl_to_rgb(h, sat.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
                Rgba { r, g, b, a: alpha(get(3))? }
            }
            "oklch" => {
                let l = channel(get(0)?, 1.0)?;
                let c = get(1)?.trim_end_matches('%').parse::<f32>().ok()?;
                let c = if get(1)?.ends_with('%') { c / 100.0 * 0.4 } else { c };
                let (r, g, b) = oklch_to_rgb(l, c, hue(get(2)?)?);
                Rgba { r, g, b, a: alpha(get(3))? }
            }
            "oklab" => {
                let axis = |s: &str| s.strip_suffix('%').map_or_else(|| s.parse::<f32>().ok(), |p| p.parse::<f32>().ok().map(|v| v / 100.0 * 0.4));
                Rgba::from_oklab([channel(get(0)?, 1.0)?, axis(get(1)?)?, axis(get(2)?)?], alpha(get(3))?)
            }
            _ => return None,
        };
        return Some(ColorValue::Rgba(rgba));
    }
    named(&lower).map(|(r, g, b)| ColorValue::Rgba(Rgba::rgb8(r, g, b)))
}

fn parse_hex(hex: &str) -> Option<Rgba> {
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |i: usize, len: usize| u8::from_str_radix(&hex[i..i + len], 16).ok();
    let full = |v: u8| v * 17;
    match hex.len() {
        3 | 4 => {
            let r = full(digit(0, 1)?);
            let g = full(digit(1, 1)?);
            let b = full(digit(2, 1)?);
            let a = if hex.len() == 4 { f32::from(full(digit(3, 1)?)) / 255.0 } else { 1.0 };
            Some(Rgba::rgb8(r, g, b).with_alpha(a))
        }
        6 | 8 => {
            let a = if hex.len() == 8 { f32::from(digit(6, 2)?) / 255.0 } else { 1.0 };
            Some(Rgba::rgb8(digit(0, 2)?, digit(2, 2)?, digit(4, 2)?).with_alpha(a))
        }
        _ => None,
    }
}

fn named(name: &str) -> Option<(u8, u8, u8)> {
    let hex: u32 = match name {
        "aliceblue" => 0xf0f8ff, "antiquewhite" => 0xfaebd7, "aqua" | "cyan" => 0x00ffff,
        "aquamarine" => 0x7fffd4, "azure" => 0xf0ffff, "beige" => 0xf5f5dc, "bisque" => 0xffe4c4,
        "black" => 0x000000, "blanchedalmond" => 0xffebcd, "blue" => 0x0000ff, "blueviolet" => 0x8a2be2,
        "brown" => 0xa52a2a, "burlywood" => 0xdeb887, "cadetblue" => 0x5f9ea0, "chartreuse" => 0x7fff00,
        "chocolate" => 0xd2691e, "coral" => 0xff7f50, "cornflowerblue" => 0x6495ed, "cornsilk" => 0xfff8dc,
        "crimson" => 0xdc143c, "darkblue" => 0x00008b, "darkcyan" => 0x008b8b, "darkgoldenrod" => 0xb8860b,
        "darkgray" | "darkgrey" => 0xa9a9a9, "darkgreen" => 0x006400, "darkkhaki" => 0xbdb76b,
        "darkmagenta" => 0x8b008b, "darkolivegreen" => 0x556b2f, "darkorange" => 0xff8c00,
        "darkorchid" => 0x9932cc, "darkred" => 0x8b0000, "darksalmon" => 0xe9967a, "darkseagreen" => 0x8fbc8f,
        "darkslateblue" => 0x483d8b, "darkslategray" | "darkslategrey" => 0x2f4f4f, "darkturquoise" => 0x00ced1,
        "darkviolet" => 0x9400d3, "deeppink" => 0xff1493, "deepskyblue" => 0x00bfff, "dimgray" | "dimgrey" => 0x696969,
        "dodgerblue" => 0x1e90ff, "firebrick" => 0xb22222, "floralwhite" => 0xfffaf0, "forestgreen" => 0x228b22,
        "fuchsia" | "magenta" => 0xff00ff, "gainsboro" => 0xdcdcdc, "ghostwhite" => 0xf8f8ff, "gold" => 0xffd700,
        "goldenrod" => 0xdaa520, "gray" | "grey" => 0x808080, "green" => 0x008000, "greenyellow" => 0xadff2f,
        "honeydew" => 0xf0fff0, "hotpink" => 0xff69b4, "indianred" => 0xcd5c5c, "indigo" => 0x4b0082,
        "ivory" => 0xfffff0, "khaki" => 0xf0e68c, "lavender" => 0xe6e6fa, "lavenderblush" => 0xfff0f5,
        "lawngreen" => 0x7cfc00, "lemonchiffon" => 0xfffacd, "lightblue" => 0xadd8e6, "lightcoral" => 0xf08080,
        "lightcyan" => 0xe0ffff, "lightgoldenrodyellow" => 0xfafad2, "lightgray" | "lightgrey" => 0xd3d3d3,
        "lightgreen" => 0x90ee90, "lightpink" => 0xffb6c1, "lightsalmon" => 0xffa07a, "lightseagreen" => 0x20b2aa,
        "lightskyblue" => 0x87cefa, "lightslategray" | "lightslategrey" => 0x778899, "lightsteelblue" => 0xb0c4de,
        "lightyellow" => 0xffffe0, "lime" => 0x00ff00, "limegreen" => 0x32cd32, "linen" => 0xfaf0e6,
        "maroon" => 0x800000, "mediumaquamarine" => 0x66cdaa, "mediumblue" => 0x0000cd, "mediumorchid" => 0xba55d3,
        "mediumpurple" => 0x9370db, "mediumseagreen" => 0x3cb371, "mediumslateblue" => 0x7b68ee,
        "mediumspringgreen" => 0x00fa9a, "mediumturquoise" => 0x48d1cc, "mediumvioletred" => 0xc71585,
        "midnightblue" => 0x191970, "mintcream" => 0xf5fffa, "mistyrose" => 0xffe4e1, "moccasin" => 0xffe4b5,
        "navajowhite" => 0xffdead, "navy" => 0x000080, "oldlace" => 0xfdf5e6, "olive" => 0x808000,
        "olivedrab" => 0x6b8e23, "orange" => 0xffa500, "orangered" => 0xff4500, "orchid" => 0xda70d6,
        "palegoldenrod" => 0xeee8aa, "palegreen" => 0x98fb98, "paleturquoise" => 0xafeeee,
        "palevioletred" => 0xdb7093, "papayawhip" => 0xffefd5, "peachpuff" => 0xffdab9, "peru" => 0xcd853f,
        "pink" => 0xffc0cb, "plum" => 0xdda0dd, "powderblue" => 0xb0e0e6, "purple" => 0x800080,
        "rebeccapurple" => 0x663399, "red" => 0xff0000, "rosybrown" => 0xbc8f8f, "royalblue" => 0x4169e1,
        "saddlebrown" => 0x8b4513, "salmon" => 0xfa8072, "sandybrown" => 0xf4a460, "seagreen" => 0x2e8b57,
        "seashell" => 0xfff5ee, "sienna" => 0xa0522d, "silver" => 0xc0c0c0, "skyblue" => 0x87ceeb,
        "slateblue" => 0x6a5acd, "slategray" | "slategrey" => 0x708090, "snow" => 0xfffafa,
        "springgreen" => 0x00ff7f, "steelblue" => 0x4682b4, "tan" => 0xd2b48c, "teal" => 0x008080,
        "thistle" => 0xd8bfd8, "tomato" => 0xff6347, "turquoise" => 0x40e0d0, "violet" => 0xee82ee,
        "wheat" => 0xf5deb3, "white" => 0xffffff, "whitesmoke" => 0xf5f5f5, "yellow" => 0xffff00,
        "yellowgreen" => 0x9acd32,
        _ => return None,
    };
    Some(((hex >> 16) as u8, (hex >> 8) as u8, hex as u8))
}
