//! What a shader that takes a picture samples: the picture itself, or the map Paper makes of it
//! first (liquid metal and gem smoke shade by the distance to the picture's edge, heatmap by
//! three blurs of its brightness). Ports of `toProcessedLiquidMetal`, `toProcessedGemSmoke`
//! and `toProcessedHeatmap`.

use std::sync::OnceLock;

use image::imageops::{self, FilterType};
use image::{GrayImage, ImageBuffer, LumaA, RgbaImage};
use rune::Pixels;

/// The most px a side a picture is sampled at.
const MAX_SIDE: u32 = 4096;
/// The most px a side an edge map is made at; it is smooth, so more would show nothing.
const MAX_MAP_SIDE: u32 = 2048;
/// Paper solves the edge distance on a picture whose smaller side is this.
const SOLVE_SIDE: f32 = 512.0;

/// What becomes of a picture before a shader samples it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Treatment {
    Plain,
    LiquidMetal,
    GemSmoke,
    Heatmap,
}

impl Treatment {
    pub(crate) fn of(shader: &str) -> Treatment {
        match shader {
            "liquid-metal" => Treatment::LiquidMetal,
            "gem-smoke" => Treatment::GemSmoke,
            "heatmap" => Treatment::Heatmap,
            _ => Treatment::Plain,
        }
    }

    pub(crate) fn apply(self, picture: RgbaImage) -> RgbaImage {
        match self {
            Treatment::Plain => fitted(picture, MAX_SIDE),
            Treatment::LiquidMetal => edge_map(&fitted(picture, MAX_MAP_SIDE), 0.0, 40, 0),
            Treatment::GemSmoke => edge_map(&fitted(picture, MAX_MAP_SIDE), 0.025, 32, 3),
            Treatment::Heatmap => heat_map(picture),
        }
    }
}

fn fitted(picture: RgbaImage, side: u32) -> RgbaImage {
    let (w, h) = picture.dimensions();
    let longest = w.max(h);
    if longest <= side {
        return picture;
    }
    let scaled = |v: u32| (u64::from(v) * u64::from(side) / u64::from(longest)).max(1) as u32;
    imageops::resize(&picture, scaled(w), scaled(h), FilterType::Triangle)
}

/// The picture a shader shows until it is given one: a lit ball over hills.
pub fn sample() -> &'static Pixels {
    static SAMPLE: OnceLock<Pixels> = OnceLock::new();
    SAMPLE.get_or_init(|| {
        const SIDE: u32 = 512;
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0)) };
        let img = RgbaImage::from_fn(SIDE, SIDE, |px, py| {
            let (x, y) = (px as f32 / SIDE as f32, py as f32 / SIDE as f32);
            let mut c = mix([0.98, 0.80, 0.62], [0.93, 0.45, 0.38], y * 1.5);
            let (dx, dy) = ((x - 0.62) / 0.2, (y - 0.36) / 0.2);
            let d = (dx * dx + dy * dy).sqrt();
            let lit = (0.75 - (dx + 0.4).hypot(dy + 0.5) * 0.45).clamp(0.0, 1.0);
            c = mix(mix([0.70, 0.13, 0.20], [1.0, 0.93, 0.78], lit), c, (d - 0.99) * 40.0);
            for (i, tone) in [[0.42, 0.30, 0.52], [0.24, 0.21, 0.42], [0.10, 0.12, 0.26]].into_iter().enumerate() {
                let k = i as f32;
                let ridge = 0.58 + 0.14 * k + 0.055 * (x * (5.0 + 2.0 * k) + 1.7 * k).sin() + 0.02 * (x * 17.0 + k).sin();
                let haze = mix(tone, [0.93, 0.62, 0.52], 0.35 - (y - ridge) * 2.0);
                c = mix(c, haze, (y - ridge) * 200.0);
            }
            let [r, g, b] = c.map(|v| (v * 255.0).round() as u8);
            image::Rgba([r, g, b, 255])
        });
        Pixels::from_rgba(SIDE, SIDE, img.into_raw())
    })
}

/// How deep each px lies inside the picture's shape in red (0 deepest, 255 at the edge and
/// outside), and the picture's own alpha in green. `inset` is the share of each side left
/// clear around the picture.
fn edge_map(picture: &RgbaImage, inset: f32, iterations: usize, smoothing: usize) -> RgbaImage {
    let (ow, oh) = picture.dimensions();
    let alpha = GrayImage::from_fn(ow, oh, |x, y| image::Luma([picture.get_pixel(x, y)[3]]));
    let placed = |w: u32, h: u32| {
        let (px, py) = ((w as f32 * inset).ceil() as u32, (h as f32 * inset).ceil() as u32);
        let (iw, ih) = ((w.saturating_sub(2 * px)).max(1), (h.saturating_sub(2 * py)).max(1));
        let mut out = GrayImage::new(w, h);
        imageops::replace(&mut out, &imageops::resize(&alpha, iw, ih, FilterType::Triangle), i64::from(px), i64::from(py));
        out
    };
    // A strip of a picture would otherwise be solved at a huge length.
    let scale = (SOLVE_SIDE / ow.min(oh) as f32).min(MAX_SIDE as f32 / ow.max(oh) as f32);
    let (w, h) = (((ow as f32 * scale).round() as u32).max(1), ((oh as f32 * scale).round() as u32).max(1));
    let shape: Vec<bool> = placed(w, h).into_raw().into_iter().map(|a| a > 0).collect();
    let depth = depth(&shape, w as usize, h as usize, iterations, smoothing);
    let deepest = depth.iter().copied().fold(0.0f32, f32::max);
    // Scaled back up with its alpha multiplied in, as a canvas scales.
    let map = ImageBuffer::<LumaA<f32>, Vec<f32>>::from_fn(w, h, |x, y| {
        let i = (y * w + x) as usize;
        if !shape[i] {
            return LumaA([0.0, 0.0]);
        }
        LumaA([if deepest > 0.0 { 1.0 - depth[i] / deepest } else { 1.0 }, 1.0])
    });
    let map = imageops::resize(&map, ow, oh, FilterType::Triangle);
    let own = placed(ow, oh);
    RgbaImage::from_fn(ow, oh, |x, y| {
        let (a, LumaA([edge, cover])) = (own.get_pixel(x, y)[0], *map.get_pixel(x, y));
        let red = match a {
            0 => 255,
            _ if cover < 0.5 / 255.0 => 0,
            _ => (edge / cover * 255.0).round().clamp(0.0, 255.0) as u8,
        };
        image::Rgba([red, a, 255, 255])
    })
}

/// A Poisson solve (red-black over-relaxation) that is 0 on the shape's edge and grows inwards.
fn depth(shape: &[bool], w: usize, h: usize, iterations: usize, smoothing: usize) -> Vec<f32> {
    const PULL: f32 = 0.01;
    const OMEGA: f32 = 1.9;
    let mut u = vec![0.0f32; w * h];
    if w < 3 || h < 3 {
        return u;
    }
    // Every neighbour of an interior px is inside the picture, so none of these overflow.
    let around = |i: usize| [i - w - 1, i - w, i - w + 1, i - 1, i + 1, i + w - 1, i + w, i + w + 1];
    let interior = |parity: usize| -> Vec<usize> {
        (1..h - 1).flat_map(|y| (1..w - 1).map(move |x| (x, y))).filter(|(x, y)| (x + y) % 2 == parity)
            .map(|(x, y)| y * w + x).filter(|&i| shape[i] && around(i).iter().all(|&n| shape[n])).collect()
    };
    let halves = [interior(0), interior(1)];
    for _ in 0..iterations {
        for &i in halves.iter().flatten() {
            let sum = u[i + 1] + u[i - 1] + u[i - w] + u[i + w];
            u[i] = OMEGA * (PULL + sum) / 4.0 + (1.0 - OMEGA) * u[i];
        }
    }
    for _ in 0..smoothing {
        let from = u.clone();
        for &i in halves.iter().flatten() {
            u[i] = (from[i] + (from[i + 1] + from[i - 1] + from[i - w] + from[i + w]) / 4.0) * 0.5;
        }
    }
    u
}

/// The picture's brightness on white with a wide margin, blurred a little (red), a lot
/// (green) and in between (blue).
fn heat_map(picture: RgbaImage) -> RgbaImage {
    const SIDE: f32 = 1000.0;
    const BLUR: usize = 150;
    const MARGIN: u32 = 375;
    let ratio = picture.width() as f32 / picture.height().max(1) as f32;
    let (iw, ih) = if ratio > 1.0 { (SIDE, (SIDE / ratio).floor()) } else { ((SIDE * ratio).floor(), SIDE) };
    let (iw, ih) = (iw.max(1.0) as u32, ih.max(1.0) as u32);
    let mut flat = picture;
    for p in flat.pixels_mut() {
        let a = u32::from(p[3]);
        for c in &mut p.0[..3] {
            *c = ((u32::from(*c) * a + 255 * (255 - a) + 127) / 255) as u8;
        }
        p[3] = 255;
    }
    let scaled = imageops::resize(&flat, iw, ih, FilterType::Triangle);
    let (w, h) = (iw + 2 * MARGIN, ih + 2 * MARGIN);
    let mut gray = vec![255u8; (w * h) as usize];
    for (x, y, p) in scaled.enumerate_pixels() {
        let v = 0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]);
        gray[((y + MARGIN) * w + x + MARGIN) as usize] = v as u8;
    }
    let (w, h) = (w as usize, h as usize);
    let blurred = |radius: usize, passes: usize| (1..passes).fold(box_blur(&gray, w, h, radius), |from, _| box_blur(&from, w, h, radius));
    #[cfg(target_arch = "wasm32")]
    let (contour, wide, inner) = (blurred(5, 1), blurred(BLUR, 3), blurred(18, 3));
    #[cfg(not(target_arch = "wasm32"))]
    let (contour, wide, inner) = std::thread::scope(|scope| {
        let wide = scope.spawn(|| blurred(BLUR, 3));
        let (contour, inner) = (blurred(5, 1), blurred(18, 3));
        (contour, wide.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)), inner)
    });
    RgbaImage::from_fn(w as u32, h as u32, |x, y| {
        let i = y as usize * w + x as usize;
        image::Rgba([contour[i], wide[i], inner[i], 255])
    })
}

/// Each px as the mean of the square `radius` px around it that lies in the picture.
pub(crate) fn box_blur(from: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    let row = |y: usize| &from[y * w..(y + 1) * w];
    // What each column of the square holds, kept up as the square moves down and then across.
    let mut columns = vec![0u32; w];
    for y in 0..radius.min(h) {
        columns.iter_mut().zip(row(y)).for_each(|(sum, v)| *sum += u32::from(*v));
    }
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        if y + radius < h {
            columns.iter_mut().zip(row(y + radius)).for_each(|(sum, v)| *sum += u32::from(*v));
        }
        if y > radius {
            columns.iter_mut().zip(row(y - radius - 1)).for_each(|(sum, v)| *sum -= u32::from(*v));
        }
        let rows = (y + radius + 1).min(h) - y.saturating_sub(radius);
        let mut sum: u32 = columns[..radius.min(w)].iter().sum();
        for x in 0..w {
            sum += columns.get(x + radius).copied().unwrap_or(0);
            if x > radius {
                sum -= columns[x - radius - 1];
            }
            let area = (rows * ((x + radius + 1).min(w) - x.saturating_sub(radius))) as u32;
            out.push(((sum + area / 2) / area) as u8);
        }
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
/// `picture` and its halvings down to one px, as a graphics card makes mipmaps.
pub(crate) fn mips(picture: RgbaImage) -> Vec<RgbaImage> {
    let mut out = vec![picture];
    while let Some(last) = out.last().filter(|p| p.width() > 1 || p.height() > 1) {
        let (w, h) = last.dimensions();
        let next = RgbaImage::from_fn((w / 2).max(1), (h / 2).max(1), |x, y| {
            let (x1, y1) = ((2 * x + 1).min(w - 1), (2 * y + 1).min(h - 1));
            let four = [(2 * x).min(w - 1), x1].into_iter().flat_map(|x| [(x, (2 * y).min(h - 1)), (x, y1)]).map(|(x, y)| last.get_pixel(x, y));
            let sum = four.fold([0u32; 4], |sum, p| std::array::from_fn(|i| sum[i] + u32::from(p[i])));
            image::Rgba(sum.map(|v| ((v + 2) / 4) as u8))
        });
        out.push(next);
    }
    out
}
