//! What CSS draws around a box and does to it once it is drawn: shadows, filters, clips, masks and
//! blend modes.

use sheet_css::Rgba;
use sheet_css::effects::Kind;
use sheet_css::paint::{Blend, FilterOp, Mix, Shadow};
use sheet_css::style::{ComputedStyle, EffectsStyle};

use super::Writer;
use super::fill::{Area, Layers, Paint, painted};
use super::ink::Ink;
use super::space::{Affine, Bounds, between, shape, union};
use super::xml::{Element, nums};
use crate::css_geom::{Radii, box_shadow_sigma, drop_shadow_sigma, filter_blur_sigma, fit_radii, inset, shadow_spread_radii, text_shadow_sigma};
use crate::paint::effect::{self, Placement};
use crate::paint::{moved_path, picture};

/// How far a blur reaches. Past three deviations nothing of it shows.
pub(super) fn reach(sigma: f32) -> f32 {
    (sigma * 3.0).ceil()
}

/// The steps of one `<filter>`, each working on what the last one drew.
struct Chain {
    steps: Vec<Element>,
    last: String,
}

impl Chain {
    fn new() -> Self {
        Self { steps: Vec::new(), last: "SourceGraphic".to_owned() }
    }

    fn add(&mut self, step: Element) -> String {
        let name = format!("s{}", self.steps.len() + 1);
        self.steps.push(step.with("result", &name));
        name
    }

    /// A blurred, moved and tinted copy of `from`.
    fn shadow(&mut self, from: &str, [x, y]: [f32; 2], sigma: f32, ink: Rgba) -> String {
        let mut at = from.to_owned();
        // A deviation of zero would draw nothing at all.
        if sigma > 0.0 {
            at = self.add(Element::new("feGaussianBlur").with("in", &at).with("stdDeviation", sigma));
        }
        if x != 0.0 || y != 0.0 {
            at = self.add(Element::new("feOffset").with("in", &at).with("dx", x).with("dy", y));
        }
        let flood = self.add(Element::new("feFlood").with("flood-color", Rgba { a: 1.0, ..ink }.to_hex()).with("flood-opacity", ink.a));
        self.add(Element::new("feComposite").with("in", flood).with("in2", at).with("operator", "in"))
    }

    fn merge(&mut self, layers: impl IntoIterator<Item = String>) -> String {
        let nodes = layers.into_iter().map(|layer| Element::new("feMergeNode").with("in", layer));
        let merged = Element::new("feMerge").children(nodes);
        self.add(merged)
    }
}

impl Writer<'_> {
    /// A `<filter>` over `area`, all of what it draws.
    fn filter(&mut self, area: Bounds, steps: Vec<Element>) -> String {
        let [x, y, w, h] = area.spread(1.0, [0.0; 2], Affine::IDENTITY).whole();
        let e = Element::new("filter").with("filterUnits", "userSpaceOnUse").with("x", x).with("y", y).with("width", w).with("height", h)
            .with("color-interpolation-filters", "sRGB").children(steps);
        let id = self.define("filter", e);
        format!("url(#{id})")
    }

    pub(super) fn blur(&mut self, area: Option<Bounds>, sigma: f32) -> Option<String> {
        let area = area.filter(|_| sigma > 0.0)?;
        Some(self.filter(area.spread(f64::from(reach(sigma)), [0.0; 2], Affine::IDENTITY), vec![Element::new("feGaussianBlur").with("stdDeviation", sigma)]))
    }

    /// CSS `filter`, in the order it is written, on something that covers `area`.
    fn filter_chain(&mut self, s: &ComputedStyle, filters: &[FilterOp], area: Option<Bounds>) -> Option<String> {
        let mut area = area?;
        let mut chain = Chain::new();
        let mut split = filters.len();
        if split > 0 && matches!(filters[split - 1], FilterOp::DropShadow(_)) {
            split -= 1;
        }
        while split > 0 && matches!(filters[split - 1], FilterOp::Blur(_)) {
            split -= 1;
        }
        let apply_filter = |chain: &mut Chain, area: &mut Bounds, ops: &[FilterOp]| {
            for op in ops {
                match *op {
                    FilterOp::Blur(blur) => {
                        let sigma = filter_blur_sigma(blur);
                        if sigma > 0.0 {
                            chain.last = chain.add(Element::new("feGaussianBlur").with("in", chain.last.clone()).with("stdDeviation", sigma));
                            *area = area.spread(f64::from(reach(sigma)), [0.0; 2], Affine::IDENTITY);
                        }
                    }
                    FilterOp::DropShadow(shadow) => {
                        let ink = shadow.color.resolve(s.color);
                        if ink.is_visible() {
                            let sigma = drop_shadow_sigma(shadow.blur);
                            let from = chain.last.clone();
                            let cast = chain.shadow(&from, [shadow.x, shadow.y], sigma, ink);
                            chain.last = chain.merge([cast, from]);
                            *area = area.and(area.spread(f64::from(reach(sigma)), [f64::from(shadow.x), f64::from(shadow.y)], Affine::IDENTITY));
                        }
                    }
                    FilterOp::Color(color) => {
                        let rows = effect::color_matrix(color).to_rows();
                        if rows != rune::ColorMatrix::IDENTITY.to_rows() {
                            chain.last = chain.add(Element::new("feColorMatrix").with("in", chain.last.clone()).with("type", "matrix").with("values", nums(rows.as_flattened())));
                        }
                    }
                }
            }
        };
        apply_filter(&mut chain, &mut area, &filters[..split]);
        for layer in s.effects.iter().flat_map(|fx| &fx.layers).filter(|l| !l.hidden) {
            match layer.kind {
                Kind::Overlay => {
                    let Rgba { r, g, b, a } = layer.color;
                    let k = 1. - a;
                    let rows = [k,0.,0.,0.,r*a, 0.,k,0.,0.,g*a, 0.,0.,k,0.,b*a, 0.,0.,0.,1.,0.];
                    chain.last = chain.add(Element::new("feColorMatrix").with("in", chain.last.clone()).with("type", "matrix").with("values", nums(&rows)));
                }
                Kind::Noise => {
                    // A grain of the same size, clipped to the original alpha.
                    let texture = chain.add(Element::new("feTurbulence").with("type", "fractalNoise").with("baseFrequency", 0.7 / layer.size));
                    let gray = chain.add(Element::new("feColorMatrix").with("in", texture).with("type", "matrix")
                        .with("values", "1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 0 0 0 0 1"));
                    let mask = chain.add(Element::new("feComposite").with("in", gray).with("in2", chain.last.clone()).with("operator", "in"));
                    let weight = layer.amount / 100.;
                    chain.last = chain.add(Element::new("feComposite").with("in", mask).with("in2", chain.last.clone())
                        .with("operator", "arithmetic").with("k2", weight).with("k3", 1. - weight));
                }
                _ => {}
            }
        }
        apply_filter(&mut chain, &mut area, &filters[split..]);
        (!chain.steps.is_empty()).then(|| self.filter(area, chain.steps))
    }

    /// Every `text-shadow` of text that covers `area`, the first one on top, with the text itself
    /// over them when `seen`.
    pub(super) fn text_shadows(&mut self, shadows: &[Shadow], current: Rgba, area: Option<Bounds>, seen: bool) -> Option<String> {
        let own = area?;
        let mut area = own;
        let mut chain = Chain::new();
        let mut layers = Vec::new();
        for shadow in shadows.iter().rev() {
            let ink = shadow.color.resolve(current);
            if !ink.is_visible() {
                continue;
            }
            let sigma = text_shadow_sigma(shadow.blur);
            layers.push(chain.shadow("SourceAlpha", [shadow.x, shadow.y], sigma, ink));
            area = area.and(own.spread(f64::from(reach(sigma)), [f64::from(shadow.x), f64::from(shadow.y)], Affine::IDENTITY));
        }
        if layers.is_empty() {
            return None;
        }
        if seen {
            layers.push("SourceGraphic".to_owned());
        }
        // A filter draws what its last step does.
        if layers.len() > 1 {
            chain.merge(layers);
        }
        Some(self.filter(area, chain.steps))
    }

    /// The outer shadows of a box, the first one on top. `cut` keeps them from showing through it.
    pub(super) fn outer_shadows(&mut self, s: &ComputedStyle, rect: [f32; 4], radii: &Radii, cut: bool) -> Vec<Element> {
        let mut out = Vec::new();
        let mut area = None;
        for shadow in s.shadows().iter().rev().filter(|shadow| !shadow.inset) {
            let ink = shadow.color.resolve(s.color);
            let [x, y, w, h] = inset(rect, [-shadow.spread; 4]);
            if !ink.is_visible() || w <= 0.0 || h <= 0.0 {
                continue;
            }
            let at = [x + shadow.x, y + shadow.y, w, h];
            let mut e = painted(shape(at, fit_radii(shadow_spread_radii(*radii, shadow.spread), w, h)), Some(&Paint::Color(ink)));
            let sigma = box_shadow_sigma(shadow.blur);
            let own = Bounds::of(at, Affine::IDENTITY);
            if let Some(filter) = self.blur(own, sigma) {
                e.set("filter", filter);
            }
            area = union(area, own.map(|own| own.spread(f64::from(reach(sigma)) + 1.0, [0.0; 2], Affine::IDENTITY)));
            out.push(e);
        }
        let Some(area) = area.filter(|_| cut) else { return out };
        let around = area.and(Bounds::of(rect, Affine::IDENTITY).unwrap_or(area)).spread(1.0, [0.0; 2], Affine::IDENTITY).whole();
        let mut hole = between((around, [[0.0; 2]; 4]), (rect, *radii));
        // Inside a clip path the rule has a name of its own.
        hole.rename("fill-rule", "clip-rule");
        let clip = self.define("cutout", Element::new("clipPath").child(hole));
        vec![Element::new("g").with("clip-path", format!("url(#{clip})")).children(out)]
    }

    /// The inner shadows of a box whose border ends at `rect`.
    pub(super) fn inner_shadows(&mut self, s: &ComputedStyle, rect: [f32; 4], radii: &Radii) -> Vec<Element> {
        let mut out = Vec::new();
        if rect[2] <= 0.0 || rect[3] <= 0.0 {
            return out;
        }
        for shadow in s.shadows().iter().rev().filter(|shadow| shadow.inset) {
            let ink = shadow.color.resolve(s.color);
            if !ink.is_visible() {
                continue;
            }
            let sigma = box_shadow_sigma(shadow.blur);
            // Everything around the hole, far enough out that its other edge blurs unseen.
            let room = reach(sigma) * 2.0 + (shadow.x.abs().max(shadow.y.abs()) + shadow.spread.abs()).ceil() + 1.0;
            let [x, y, w, h] = inset(rect, [shadow.spread; 4]);
            let hole = ([x + shadow.x, y + shadow.y, w, h], fit_radii(shadow_spread_radii(*radii, -shadow.spread), w, h));
            let around = inset(rect, [-room; 4]);
            let mut e = painted(between((around, [[0.0; 2]; 4]), hole), Some(&Paint::Color(ink)));
            if let Some(filter) = self.blur(Bounds::of(around, Affine::IDENTITY), sigma) {
                e.set("filter", filter);
            }
            out.push(e);
        }
        if out.is_empty() {
            return out;
        }
        let clip = self.clip(rect, *radii);
        vec![Element::new("g").with("clip-path", clip).children(out)]
    }

    /// The group that holds a box and everything in it, with what its style does to them together.
    /// `rect` is where box `i` is, and `takes` picks the filters to keep.
    pub(super) fn group(&mut self, s: &ComputedStyle, rect: [f32; 4], i: usize, takes: impl Fn(&FilterOp) -> bool) -> Element {
        let mut g = Element::new("g");
        if let Some(transform) = Affine::of(rect, s).written() {
            g.set("transform", transform);
        }
        let isolates = self.isolates(i, s);
        let Some(fx) = s.effects.as_deref() else {
            let g = faded(g, s);
            return if isolates { g.with("style", "isolation:isolate") } else { g };
        };
        let filters: Vec<FilterOp> = fx.filter.iter().copied().filter(|op| takes(op)).collect();
        if !filters.is_empty() || fx.layers.iter().any(|l| !l.hidden && matches!(l.kind, Kind::Noise | Kind::Overlay)) {
            let [x, y] = self.origin;
            let drawn = Ink::new(self.scene, self.declared, self.ratio).inside(i, Affine::translate(-x, -y));
            if let Some(filter) = self.filter_chain(s, &filters, drawn) {
                g.set("filter", filter);
            }
        }
        if let Some(clip) = &fx.clip {
            let (d, even_odd) = effect::clip_path(clip, rect[2], rect[3]);
            let mut path = Element::new("path").with("d", moved_path(&d, [rect[0], rect[1]]));
            if even_odd {
                path.set("clip-rule", "evenodd");
            }
            let clip = self.define("clip", Element::new("clipPath").child(path));
            g.set("clip-path", format!("url(#{clip})"));
        }
        if !fx.mask_images.is_empty() {
            let mask = self.mask(s, fx, rect, i);
            g.set("mask", format!("url(#{mask})"));
        }
        g = faded(g, s);
        if fx.material.is_some() {
            self.note("Native materials retain their tint. SVG 1.1 cannot blur or refract the artwork behind a layer.");
        } else if fx.backdrop_blurs().any(|v| v > 0.) {
            self.note("Backdrop blur was left out: SVG 1.1 can't blur what is behind a layer.");
        } else if fx.backdrop_filter.iter().any(|op| matches!(op, FilterOp::Color(_))) {
            self.note("Backdrop color filters were left out because SVG 1.1 cannot filter the artwork behind a layer.");
        }
        let mut style = Vec::new();
        if let Some(mode) = blend_name(fx.blend) {
            self.note("Blend modes were kept as CSS, which SVG 1.1 doesn't have: some apps ignore them.");
            style.push(format!("mix-blend-mode:{mode}"));
        }
        if isolates {
            style.push("isolation:isolate".to_owned());
        }
        if !style.is_empty() {
            g.set("style", style.join(";"));
        }
        g
    }

    /// The CSS mask of box `i`: what its layers cover is drawn in white, which SVG keeps, over nothing.
    fn mask(&mut self, s: &ComputedStyle, fx: &EffectsStyle, rect: [f32; 4], i: usize) -> String {
        let scene = self.scene;
        let layers = Layers { placement: Placement::mask(fx), s, rect, white: true };
        let area = Area { rect, radii: [[0.0; 2]; 4], seen: rect };
        let mut drawn = Vec::new();
        for (k, img) in fx.mask_images.iter().enumerate().rev() {
            match picture::own_mask(&scene.styled, &scene.layout.boxes[i], img) {
                Some(id) => drawn.extend(self.own_mask(i, id, rect)),
                None => drawn.extend(self.layer(&layers, img, k, &area)),
            }
        }
        let [x, y, w, h] = rect;
        self.define("mask", Element::new("mask").with("maskUnits", "userSpaceOnUse").with("x", x).with("y", y).with("width", w).with("height", h).children(drawn))
    }
}

fn faded(g: Element, s: &ComputedStyle) -> Element {
    if s.opacity < 0.999 { g.with("opacity", s.opacity) } else { g }
}

/// The CSS name of a blend mode that isn't `normal`.
pub(super) fn blend_name(blend: Blend) -> Option<&'static str> {
    Some(match blend {
        Blend::Normal => return None,
        Blend::Multiply => "multiply",
        Blend::Screen => "screen",
        Blend::PlusLighter => "plus-lighter",
        Blend::Mixed(mix) => match mix {
            Mix::Overlay => "overlay",
            Mix::ColorDodge => "color-dodge",
            Mix::ColorBurn => "color-burn",
            Mix::HardLight => "hard-light",
            Mix::SoftLight => "soft-light",
            Mix::Difference => "difference",
            Mix::Exclusion => "exclusion",
            Mix::Hue => "hue",
            Mix::Saturation => "saturation",
            Mix::Color => "color",
            Mix::Luminosity => "luminosity",
            Mix::Darken => "darken",
            Mix::Lighten => "lighten",
        },
    })
}
