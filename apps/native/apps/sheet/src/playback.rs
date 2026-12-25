//! Playing a layer's motion on the canvas: its `animation` through the document's `@keyframes`,
//! and its `transition` from rest to its `:hover` look and back.
//!
//! A [`Playback`] answers, for a moment on the frame clock, the inline styles the layer shows
//! then. The editor previews those each frame (nothing is saved) and puts the layer back when
//! the playback ends or stops.

use std::collections::BTreeMap;

use sheet_model::{Condition, Document};

use crate::motion::Motion;

/// A timing function: what share of the change has happened at a share of the time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Bezier(f32, f32, f32, f32),
    /// `steps(n, …)`; `start` jumps at the start of each step instead of its end.
    Steps { n: u32, start: bool },
}

impl Easing {
    pub const LINEAR: Easing = Easing::Bezier(0.0, 0.0, 1.0, 1.0);
    pub const EASE: Easing = Easing::Bezier(0.25, 0.1, 0.25, 1.0);

    /// A CSS timing function; anything unreadable is `ease`, as CSS's initial value.
    pub fn parse(css: &str) -> Easing {
        let css = css.trim().to_ascii_lowercase();
        let args = |f: &str| css.strip_prefix(f).and_then(|r| r.strip_suffix(')')).map(|a| a.split(',').map(str::trim).map(str::to_owned).collect::<Vec<_>>());
        match css.as_str() {
            "linear" => return Easing::LINEAR,
            "ease-in" => return Easing::Bezier(0.42, 0.0, 1.0, 1.0),
            "ease-out" => return Easing::Bezier(0.0, 0.0, 0.58, 1.0),
            "ease-in-out" => return Easing::Bezier(0.42, 0.0, 0.58, 1.0),
            "step-start" => return Easing::Steps { n: 1, start: true },
            "step-end" => return Easing::Steps { n: 1, start: false },
            _ => {}
        }
        if let Some(a) = args("cubic-bezier(") {
            let n: Vec<f32> = a.iter().filter_map(|v| v.parse().ok()).collect();
            if let [x1, y1, x2, y2] = n[..] {
                return Easing::Bezier(x1.clamp(0.0, 1.0), y1, x2.clamp(0.0, 1.0), y2);
            }
        }
        if let Some(a) = args("steps(") {
            let n = a.first().and_then(|v| v.parse::<u32>().ok()).unwrap_or(1).max(1);
            let start = a.get(1).is_some_and(|p| p == "start" || p == "jump-start");
            return Easing::Steps { n, start };
        }
        Easing::EASE
    }

    /// The eased share at `t` (0–1).
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Steps { n, start } => {
                let n = n as f32;
                let k = if start { (t * n).ceil() } else { (t * n).floor() };
                (k / n).min(1.0)
            }
            Easing::Bezier(x1, y1, x2, y2) => {
                let curve = |a: f32, b: f32, s: f32| 3.0 * a * s * (1.0 - s).powi(2) + 3.0 * b * s * s * (1.0 - s) + s.powi(3);
                // Find the curve's parameter whose x is `t` by bisection; x rises with it.
                let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
                for _ in 0..24 {
                    let mid = (lo + hi) / 2.0;
                    if curve(x1, x2, mid) < t { lo = mid } else { hi = mid }
                }
                curve(y1, y2, (lo + hi) / 2.0)
            }
        }
    }
}

/// A CSS time in seconds: `200ms`, `0.3s`, or a bare number of milliseconds.
pub fn seconds(css: &str) -> Option<f32> {
    let css = css.trim();
    if let Some(ms) = css.strip_suffix("ms") {
        return ms.trim().parse::<f32>().ok().map(|v| v / 1000.0);
    }
    if let Some(s) = css.strip_suffix('s') {
        return s.trim().parse().ok();
    }
    css.parse::<f32>().ok().map(|v| v / 1000.0)
}

/// The value between `a` and `b` at share `t`. Colours mix in sRGB; values with the same shape
/// (`translateY(16px)` and `translateY(0px)`) mix number by number; anything else flips halfway.
pub fn mix(a: &str, b: &str, t: f32) -> String {
    use sheet_css::color::{ColorValue, parse_color};
    if let (Some(ColorValue::Rgba(x)), Some(ColorValue::Rgba(y))) = (parse_color(a), parse_color(b)) {
        let l = |p: f32, q: f32| p + (q - p) * t;
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round();
        return format!("rgba({}, {}, {}, {})", byte(l(x.r, y.r)), byte(l(x.g, y.g)), byte(l(x.b, y.b)), (l(x.a, y.a) * 1000.0).round() / 1000.0);
    }
    let (a, b) = match (a.trim(), b.trim()) {
        ("none", other) => (identity(other).unwrap_or_else(|| "none".into()), other.to_owned()),
        (other, "none") => (other.to_owned(), identity(other).unwrap_or_else(|| "none".into())),
        (x, y) => (x.to_owned(), y.to_owned()),
    };
    let (sa, na) = shape(&a);
    let (sb, nb) = shape(&b);
    if sa != sb || na.len() != nb.len() {
        return if t < 0.5 { a } else { b };
    }
    let mut out = String::new();
    for (i, text) in sa.iter().enumerate() {
        out.push_str(text);
        if let (Some(x), Some(y)) = (na.get(i), nb.get(i)) {
            let v = x + (y - x) * t;
            out.push_str(&format!("{}", (v * 1000.0).round() / 1000.0));
        }
    }
    out
}

/// `value` split into the text around its numbers, and the numbers.
fn shape(value: &str) -> (Vec<String>, Vec<f32>) {
    let (mut texts, mut nums) = (vec![String::new()], Vec::new());
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let starts_number = c.is_ascii_digit()
            || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit))
            || (c == '-' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit() || *n == '.'));
        // A digit inside a word (`translate3d`, `#1f1f1f`) belongs to the word.
        let in_word = texts.last().and_then(|t| t.chars().last()).is_some_and(|p| p.is_ascii_alphanumeric() || p == '#' || p == '-');
        if starts_number && !in_word {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            nums.push(chars[start..i].iter().collect::<String>().parse().unwrap_or(0.0));
            texts.push(String::new());
        } else {
            if let Some(t) = texts.last_mut() {
                t.push(c);
            }
            i += 1;
        }
    }
    (texts, nums)
}

/// The identity for a supported transform or filter list, in the same units.
fn identity(value: &str) -> Option<String> {
    let (texts, nums) = shape(value);
    let mut out = String::new();
    for (i, text) in texts.iter().enumerate() {
        out.push_str(text);
        if i < nums.len() {
            let (head, _) = out.rsplit_once('(')?;
            let function = head.rsplit([' ', ')']).next().unwrap_or("").trim();
            let one = matches!(function, "scale" | "scaleX" | "scaleY" | "scaleZ" | "scale3d"
                | "brightness" | "contrast" | "opacity" | "saturate");
            let zero = matches!(function, "translate" | "translateX" | "translateY" | "translateZ" | "translate3d"
                | "rotate" | "rotateX" | "rotateY" | "rotateZ" | "skew" | "skewX" | "skewY"
                | "blur" | "grayscale" | "hue-rotate" | "invert" | "sepia");
            if !one && !zero {
                return None;
            }
            out.push_str(if zero { "0" } else if texts[i + 1].starts_with('%') { "100" } else { "1" });
        }
    }
    Some(out)
}

/// One property's keyframes: offset (0–1), value, and the easing a keyframe sets for the
/// stretch after it (`animation-timing-function` inside a block, as Tailwind's `bounce` uses).
type Points = Vec<(f32, String, Option<Easing>)>;

/// The keyframes of `@keyframes name` in `doc`, by property, with blocks merged by offset.
fn keyframes(doc: &Document, name: &str, viewport: (f32, f32)) -> BTreeMap<String, Points> {
    let mut by_prop: BTreeMap<String, Points> = BTreeMap::new();
    for sheet in doc.ordered_stylesheets() {
        let mut previous = None;
        for rule in sheet.ordered_rules() {
            let conditions = rule.conditions.as_slice();
            let new_definition = previous.replace(conditions) != Some(conditions);
            if !conditions.iter().any(|c| matches!(c, Condition::Keyframes { name: n, .. } if keyframe_name(n) == keyframe_name(name)))
                || !conditions.iter().all(|c| match c {
                    Condition::Keyframes { .. } => true,
                    Condition::Media { query } => sheet_css::cascade::media_matches(query, viewport, false),
                    Condition::Supports { query } => sheet_css::cascade::supports_matches(query),
                    Condition::Container { .. } => false,
                })
            {
                continue;
            }
            if new_definition {
                by_prop.clear();
            }
            let easing = rule.declarations.get("animation-timing-function").map(|e| Easing::parse(e));
            // An important or invalid declaration doesn't count, so the one before it still does.
            let mut declarations: Vec<_> = rule.declarations.iter().filter(|(k, _)| *k != "animation-timing-function").filter_map(|(k, v)| {
                let (value, important) = crate::motion::priority(v);
                let has_var = value.as_bytes().windows(4).any(|w| w.eq_ignore_ascii_case(b"var("));
                (!important && (has_var || !sheet_css::cascade::drops_declaration(k, value))).then_some((k, value))
            }).collect();
            declarations.sort_by_key(|(k, _)| sheet_css::shorthand::declaration_order(k.as_str()));
            for offset in rule.selector.split(',').filter_map(offset) {
                for &(k, value) in &declarations {
                    for (property, value) in sheet_css::shorthand::expand(k, value) {
                        let points = by_prop.entry(property).or_default();
                        points.retain(|(o, _, _)| (*o - offset).abs() > f32::EPSILON);
                        points.push((offset, value, easing));
                    }
                }
            }
        }
    }
    for points in by_prop.values_mut() {
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    by_prop
}

fn keyframe_name(name: &str) -> &str {
    name.strip_prefix('"').and_then(|n| n.strip_suffix('"'))
        .or_else(|| name.strip_prefix('\'').and_then(|n| n.strip_suffix('\'')))
        .unwrap_or(name)
}

/// Prefer the original playable name. A generated suffix can be reused only when
/// its active keyframes match this preset, so another authored animation stays intact.
pub fn preset_keyframe_name(doc: &Document, preset: &crate::motion::Preset, viewport: (f32, f32)) -> String {
    if !has_keyframes(doc, preset.name) || !keyframes(doc, preset.name, viewport).is_empty() {
        return preset.name.to_owned();
    }
    let mut expected: BTreeMap<String, Points> = BTreeMap::new();
    for (selector, declarations) in preset.frames {
        for position in selector.split(',').filter_map(offset) {
            for &(property, value) in *declarations {
                expected.entry(property.into()).or_default().push((position, value.into(), None));
            }
        }
    }
    for points in expected.values_mut() {
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let mut suffix = 2_u64;
    loop {
        let name = format!("{}-{suffix}", preset.name);
        if !has_keyframes(doc, &name) || keyframes(doc, &name, viewport) == expected {
            return name;
        }
        suffix += 1;
    }
}

/// Whether `doc` has `@keyframes name`.
pub fn has_keyframes(doc: &Document, name: &str) -> bool {
    doc.stylesheets.values().any(|s| s.rules.values().any(|r| r.conditions.iter().any(|c| matches!(c, Condition::Keyframes { name: n, .. } if keyframe_name(n) == keyframe_name(name)))))
}

/// Every `@keyframes` name in `doc`, sorted.
pub fn keyframe_names(doc: &Document) -> Vec<String> {
    let mut names: Vec<String> = doc.stylesheets.values().flat_map(|s| s.rules.values()).flat_map(|r| r.conditions.iter()).filter_map(|c| match c {
        Condition::Keyframes { name, .. } => Some(name.clone()),
        _ => None,
    }).collect();
    names.sort();
    names.dedup();
    names
}

fn offset(sel: &str) -> Option<f32> {
    match sel.trim().to_ascii_lowercase().as_str() {
        "from" => Some(0.0),
        "to" => Some(1.0),
        s => s.strip_suffix('%')?.trim().parse::<f32>().ok().map(|p| (p / 100.0).clamp(0.0, 1.0)),
    }
}

/// Fills omitted endpoints once, using the element's resting value.
fn fill_endpoints(points: &mut Points, base: &str) {
    if let Some((offset, value, _)) = points.first()
        && *offset > 0.0
    {
        points.insert(0, (0.0, if base.is_empty() { value.clone() } else { base.into() }, None));
    }
    if let Some((offset, value, _)) = points.last()
        && *offset < 1.0
    {
        points.push((1.0, if base.is_empty() { value.clone() } else { base.into() }, None));
    }
}

fn sample(points: &Points, p: f32, easing: Easing) -> Option<String> {
    let a = points.partition_point(|point| point.0 < p).saturating_sub(1).min(points.len().saturating_sub(2));
    let (a, b) = (points.get(a)?, points.get(a + 1)?);
    let span = (b.0 - a.0).max(f32::EPSILON);
    Some(mix(&a.1, &b.1, a.2.unwrap_or(easing).at((p - a.0) / span)))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub duration: f32,
    pub delay: f32,
    pub easing: Easing,
}

impl Timing {
    /// The timing of one shorthand layer; with no duration it is CSS's 0s.
    fn of(motion: Motion, layer: &crate::motion::Layer) -> Timing {
        let part = |name: &str| motion.index(name).and_then(|i| layer.parts.get(i)).map(String::as_str).unwrap_or("");
        Timing {
            duration: seconds(part("duration")).unwrap_or(0.0).max(0.0),
            delay: seconds(part("delay")).unwrap_or(0.0),
            easing: if part("easing").is_empty() { Easing::EASE } else { Easing::parse(part("easing")) },
        }
    }
}

/// How many times an animation plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Repeat {
    Times(f32),
    Forever,
}

#[derive(Clone, Debug, PartialEq)]
struct AnimationTrack {
    props: BTreeMap<String, Points>,
    timing: Timing,
    repeat: Repeat,
    alternate: bool,
    reverse: bool,
    backwards: bool,
    forwards: bool,
}

impl AnimationTrack {
    fn elapsed(&self, t: f32) -> f32 {
        (t - self.timing.delay).max(0.0) / self.timing.duration
    }

    fn ended(&self, t: f32) -> bool {
        t >= self.timing.delay && matches!(self.repeat, Repeat::Times(n) if self.elapsed(t) >= n)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct TransitionTrack {
    /// Property → (rest, hover, timing), for each property the transition covers that changes.
    props: BTreeMap<String, (String, String, Timing)>,
}

impl TransitionTrack {
    /// When the slowest property has gone to its hover look.
    fn forward(&self) -> f32 {
        self.props.values().map(|(_, _, t)| t.delay + t.duration).fold(0.0, f32::max)
    }
}

/// How long the hover look holds before the transition plays back.
const HOLD: f32 = 0.5;

/// A layer's motion, playing from `start` on the frame clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Playback {
    pub id: String,
    pub start: f64,
    animations: Vec<AnimationTrack>,
    transition: Option<TransitionTrack>,
}

/// Why a layer has nothing to play.
#[derive(Clone, Debug, PartialEq)]
pub enum Silent {
    /// No `transition` or `animation`.
    NoMotion,
    /// `animation` names keyframes the document doesn't have.
    MissingKeyframes(String),
    /// A transition with no `:hover` look that changes what it covers.
    NoHoverLook,
    /// Everything it would play takes no time.
    ZeroDuration,
    /// Every keyframed property is overridden by an important declaration.
    ImportantStyles,
}

impl Silent {
    pub fn message(&self) -> String {
        match self {
            Silent::NoMotion => "This layer has no transition or animation to play. Add one from the Motion section.".into(),
            Silent::MissingKeyframes(name) => format!("No @keyframes named \u{201c}{name}\u{201d} in this design, so the animation can't play. Pick a preset from Keyframes."),
            Silent::NoHoverLook => "The transition has nothing to animate: no :hover rule changes this layer. Add a `:hover` rule in CSS, then press Play.".into(),
            Silent::ZeroDuration => "The motion takes 0ms. Set a duration, then press Play.".into(),
            Silent::ImportantStyles => "The animation cannot change these properties because they are set with !important.".into(),
        }
    }
}

impl Playback {
    #[cfg(test)]
    fn new(doc: &Document, id: &str, rest: BTreeMap<String, String>, hover: BTreeMap<String, String>, start: f64) -> Result<Playback, Silent> {
        Self::new_in(doc, id, rest, hover, start, (1440.0, 900.0))
    }

    /// Resolves the selected layer's authored and hover styles into playable tracks.
    pub fn new_in(doc: &Document, id: &str, rest: BTreeMap<String, String>, hover: BTreeMap<String, String>, start: f64, viewport: (f32, f32)) -> Result<Playback, Silent> {
        use crate::motion::priority;
        let mut silent = Silent::NoMotion;
        let animations: Vec<_> = Motion::Animation.effective_layers(&rest).into_iter().filter_map(|layer| {
            let timing = Timing::of(Motion::Animation, &layer);
            let name = &layer.parts[0];
            let mut props = keyframes(doc, name, viewport);
            let repeat = match layer.parts[3].trim().to_ascii_lowercase().as_str() {
                "infinite" => Repeat::Forever,
                value => Repeat::Times(value.parse::<f32>().unwrap_or(1.0).max(0.0)),
            };
            let has = |k: &str| layer.extra.iter().any(|e| e.eq_ignore_ascii_case(k));
            if props.is_empty() {
                silent = Silent::MissingKeyframes(name.clone());
                return None;
            }
            if timing.duration <= 0.0 {
                silent = Silent::ZeroDuration;
                return None;
            }
            props.retain(|key, points| {
                let fallback = if matches!(key.as_str(), "height" | "width") { "auto".to_owned() } else { initial(key) };
                let (base, important) = rest.get(key).map_or((fallback.as_str(), false), |value| priority(value));
                if !important {
                    fill_endpoints(points, base);
                }
                !important
            });
            if props.is_empty() {
                silent = Silent::ImportantStyles;
                return None;
            }
            Some(AnimationTrack {
                props, timing, repeat,
                alternate: has("alternate") || has("alternate-reverse"),
                reverse: has("reverse") || has("alternate-reverse"),
                backwards: has("backwards") || has("both"),
                forwards: has("forwards") || has("both"),
            })
        }).collect();
        let layers = Motion::Transition.effective_layers(&rest);
        let transition = if layers.is_empty() {
            None
        } else {
            let mut covers: Vec<(String, Timing)> = Vec::new();
            for layer in &layers {
                let timing = Timing::of(Motion::Transition, layer);
                let prop = if layer.parts[0].trim().is_empty() { "all".to_owned() } else { layer.parts[0].to_ascii_lowercase() };
                covers.push((prop, timing));
            }
            let timing_of = |k: &str| covers.iter().rev().find(|(p, _)| p == "all" || p == k || k.starts_with(&format!("{p}-"))).map(|(_, t)| *t);
            let keys: std::collections::BTreeSet<_> = rest.keys().chain(hover.keys()).collect();
            let mut changes = false;
            let props: BTreeMap<_, _> = keys.into_iter()
                .filter(|k| !k.starts_with("transition") && !k.starts_with("animation"))
                .filter_map(|k| {
                    let fallback = initial(k);
                    let a = rest.get(k).map_or(fallback.as_str(), |value| priority(value).0);
                    let b = hover.get(k).map_or(fallback.as_str(), |value| priority(value).0);
                    use sheet_css::color::parse_color;
                    let same_color = k == "color" && parse_color(a).is_some_and(|color| Some(color) == parse_color(b));
                    if a == b || same_color || a.is_empty() || b.is_empty() { return None; }
                    changes = true;
                    timing_of(k).filter(|t| t.duration > 0.0).map(|t| (k.clone(), (a.to_owned(), b.to_owned(), t)))
                }).collect();
            if props.is_empty() {
                if animations.is_empty() && silent == Silent::NoMotion {
                    silent = if changes { Silent::ZeroDuration } else { Silent::NoHoverLook };
                }
                None
            } else {
                Some(TransitionTrack { props })
            }
        };
        if animations.is_empty() && transition.is_none() {
            return Err(silent);
        }
        Ok(Playback { id: id.to_owned(), start, animations, transition })
    }

    /// The inline styles the layer shows at `clock`, or `None` once everything has played.
    pub fn styles_at(&self, clock: f64) -> Option<BTreeMap<String, Option<String>>> {
        let (styles, running) = self.sample(clock);
        running.then_some(styles)
    }

    pub(crate) fn sample(&self, clock: f64) -> (BTreeMap<String, Option<String>>, bool) {
        let t = (clock - self.start).max(0.0) as f32;
        let mut out = BTreeMap::new();
        let mut running = false;
        for an in &self.animations {
            let Timing { delay, easing, .. } = an.timing;
            let done = an.ended(t);
            let elapsed = match an.repeat {
                Repeat::Times(n) if done => n,
                _ => an.elapsed(t),
            };
            running |= !done;
            if (done && !an.forwards) || (t < delay && !an.backwards) {
                continue;
            }
            let mut round = elapsed.floor();
            let mut p = elapsed - round;
            if done && round > 0.0 && p == 0.0 {
                round -= 1.0;
                p = 1.0;
            }
            if an.alternate && round.rem_euclid(2.0) == 1.0 {
                p = 1.0 - p;
            }
            if an.reverse {
                p = 1.0 - p;
            }
            for (k, points) in &an.props {
                if let Some(v) = sample(points, p, easing) {
                    out.insert(k.clone(), Some(v));
                }
            }
        }
        if let Some(tr) = &self.transition {
            // Rest → hover, hold, hover → rest; each property keeps its own delay, duration
            // and easing both ways, as in a browser.
            let back = tr.forward() + HOLD;
            if t < back + tr.forward() {
                running = true;
                for (k, (a, b, timing)) in &tr.props {
                    let Timing { duration: d, delay, easing } = *timing;
                    let share = if t < back {
                        easing.at(((t - delay) / d).clamp(0.0, 1.0))
                    } else {
                        1.0 - easing.at(((t - back - delay) / d).clamp(0.0, 1.0))
                    };
                    out.insert(k.clone(), Some(format!("{} !important", mix(a, b, share))));
                }
            }
        }
        (out, running)
    }

    /// Wait for a delayed track or the end of a hover hold when nothing is moving.
    pub fn next_wake(&self, clock: f64) -> std::time::Duration {
        let t = (clock - self.start).max(0.0) as f32;
        let mut wait = f32::INFINITY;
        for track in &self.animations {
            let delay = track.timing.delay;
            if t < delay {
                wait = wait.min(delay - t);
            } else if !track.ended(t) {
                return std::time::Duration::ZERO;
            }
        }
        if let Some(track) = &self.transition {
            let forward = track.forward();
            let back = forward + HOLD;
            let end = back + forward;
            if t < end {
                let (elapsed, boundary) = if t < back { (t, back) } else { (t - back, end) };
                wait = wait.min(boundary - t);
                for (_, _, timing) in track.props.values() {
                    let elapsed = elapsed - timing.delay;
                    if elapsed < 0.0 {
                        wait = wait.min(-elapsed);
                    } else if elapsed < timing.duration {
                        return std::time::Duration::ZERO;
                    }
                }
            }
        }
        std::time::Duration::try_from_secs_f32(wait).unwrap_or_default()
    }

    /// When the last animation is over, or `None` when there is none or it never is.
    pub(crate) fn ends(&self) -> Option<f64> {
        self.animations.iter().map(|a| match a.repeat {
            Repeat::Times(n) => Some(self.start + f64::from(a.timing.delay + a.timing.duration * n)),
            Repeat::Forever => None,
        }).collect::<Option<Vec<_>>>()?.into_iter().reduce(f64::max)
    }

    /// Reads `auto` as the size the layer has, so a panel can grow to its content.
    pub(crate) fn measure(&mut self, [w, h]: [f32; 2]) {
        for track in &mut self.animations {
            for (key, size) in [("width", w), ("height", h)] {
                let Some(points) = track.props.get_mut(key).filter(|p| p.iter().any(|(_, v, _)| v == "auto")) else { continue };
                for (_, value, _) in points {
                    if value == "auto" { *value = format!("{size}px") } else if value == "0" { *value = "0px".into() }
                }
            }
        }
    }

    /// Whether this playback loops until stopped.
    pub fn forever(&self) -> bool {
        self.animations.iter().any(|a| a.repeat == Repeat::Forever)
    }
}

/// A property's value when nothing sets it, for the ones motion commonly moves.
/// Only the forward half of a transition, from the last visible values to the new cascade.
#[derive(Default)]
pub(crate) struct LiveTransition {
    properties: BTreeMap<String, LiveProperty>,
}

struct LiveProperty {
    start: f64,
    from: String,
    to: String,
    timing: Timing,
}

impl LiveTransition {
    pub(crate) fn retarget(&mut self, previous: &BTreeMap<String, String>, to: &BTreeMap<String, String>, clock: f64) {
        use crate::motion::priority;
        let layers = Motion::Transition.effective_layers(to);
        self.properties.retain(|key, property| property.running(clock) && Self::timing(&layers, key).is_some());
        for key in previous.keys().chain(to.keys()).collect::<std::collections::BTreeSet<_>>() {
            // `transition: all` leaves out what cannot be mixed, so what closes goes at once.
            if key == "display" || key.starts_with("transition") || key.starts_with("animation") || key.starts_with("--") {
                continue;
            }
            let fallback = initial(key);
            let before = previous.get(key).map_or(fallback.as_str(), |v| priority(v).0);
            let after = to.get(key).map_or(fallback.as_str(), |v| priority(v).0);
            if before == after {
                continue;
            }
            let from = self.properties.remove(key)
                .map_or_else(|| before.to_owned(), |property| property.value(clock));
            let Some(timing) = Self::timing(&layers, key) else { continue };
            if !from.is_empty() && !after.is_empty() && from != after {
                self.properties.insert(key.clone(), LiveProperty { start: clock, from, to: after.into(), timing });
            }
        }
    }

    fn timing(layers: &[crate::motion::Layer], key: &str) -> Option<Timing> {
        let layer = layers.iter().rev().find(|layer| {
            let prop = layer.parts[0].trim();
            prop.is_empty() || prop == "all" || key == prop || key.strip_prefix(prop).is_some_and(|rest| rest.starts_with('-'))
        })?;
        let timing = Timing::of(Motion::Transition, layer);
        (timing.delay + timing.duration > 0.0).then_some(timing)
    }

    pub(crate) fn running(&self, clock: f64) -> bool {
        self.properties.values().any(|property| property.running(clock))
    }

    pub(crate) fn values_at(&self, clock: f64) -> BTreeMap<String, String> {
        self.properties.iter().filter(|(_, property)| property.running(clock))
            .map(|(key, property)| (key.clone(), property.value(clock))).collect()
    }

    pub(crate) fn next_wake(&self, clock: f64) -> Option<std::time::Duration> {
        self.properties.values().filter(|property| property.running(clock))
            .map(|property| std::time::Duration::from_secs_f64(
                (property.start + f64::from(property.timing.delay) - clock).max(0.0),
            )).min()
    }
}

impl LiveProperty {
    fn running(&self, clock: f64) -> bool {
        clock - self.start < f64::from(self.timing.delay + self.timing.duration)
    }

    fn value(&self, clock: f64) -> String {
        let elapsed = (clock - self.start) as f32 - self.timing.delay;
        if elapsed < 0.0 {
            self.from.clone()
        } else if self.timing.duration == 0.0 {
            self.to.clone()
        } else {
            mix(&self.from, &self.to, self.timing.easing.at((elapsed / self.timing.duration).clamp(0.0, 1.0)))
        }
    }
}

fn initial(prop: &str) -> String {
    match prop {
        "opacity" => "1",
        "transform" | "filter" | "box-shadow" => "none",
        "background-color" => "transparent",
        _ => "",
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keyframe_counts_a_longhand_over_the_shorthand_beside_it() {
        let doc = Document::empty("d", "D", 0.0);
        let html = "<style>@keyframes round{from,to{border-radius:20px;border-bottom-left-radius:0px}}</style><div></div>";
        let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
        let doc = doc.apply(&sheet_model::Transaction::new("Import", import.operations)).unwrap().document;
        let frames = keyframes(&doc, "round", (1440.0, 900.0));
        let values = |name: &str| frames[name].iter().map(|(_, value, _)| value.as_str()).collect::<Vec<_>>();
        assert_eq!((values("border-bottom-left-radius"), values("border-top-left-radius")), (vec!["0px"; 2], vec!["20px"; 2]));
    }

    #[test]
    fn a_radius_css_cannot_read_leaves_the_keyframe_before_it() {
        let frames = |keyframes: &str| {
            let doc = Document::empty("d", "D", 0.0);
            let html = format!("<style>@keyframes round{{{keyframes}}}</style><div></div>");
            let import = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).unwrap();
            let doc = doc.apply(&sheet_model::Transaction::new("Import", import.operations)).unwrap().document;
            super::keyframes(&doc, "round", (1440.0, 900.0))
        };
        let corners = ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"];
        let twenty: Points = vec![(0.0, "20px".into(), None), (1.0, "20px".into(), None)];
        for css in [
            "from,to{border-radius:20px;border-bottom-left-radius:-3px}",
            "from,to{border-radius:20px;border-bottom-left-radius:auto}",
            "from,to{border-radius:20px} from,to{border-bottom-left-radius:-3px}",
            // None of the corners of an invalid shorthand count, not even the ones that could.
            "from,to{border-radius:20px} from,to{border-radius:5px -3px}",
        ] {
            let frames = frames(css);
            for corner in corners {
                assert_eq!(frames.get(corner), Some(&twenty), "{css}: {corner}");
            }
        }
        // With nothing before it there is no keyframe at all, and a variable is still a value.
        assert!(frames("from,to{border-bottom-left-radius:-3px}").is_empty());
        assert_eq!(frames("from,to{border-radius:20px;border-bottom-left-radius:var(--r)}")["border-bottom-left-radius"][0].1, "var(--r)");
        let bg = frames("from{background:red var(--pos,0% 0%)}to{background:blue var(--pos,0% 0%)}");
        let bg_colors: Vec<_> = bg["background-color"].iter().map(|(_, v, _)| v.as_str()).collect();
        assert_eq!(bg_colors, vec!["red", "blue"]);
    }

    #[test]
    fn repeat_sampling_and_scheduling_agree_near_the_float_boundary() {
        let doc = Document::empty("d", "D", 0.0);
        let html = "<style>@keyframes fade{from{opacity:0}to{opacity:1}}</style><div></div>";
        let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).unwrap();
        let doc = doc.apply(&sheet_model::Transaction::new("Import", import.operations)).unwrap().document;
        let rest = BTreeMap::from([("animation".into(), "fade 900ms linear 3, fade 1s linear 10s".into())]);
        let play = Playback::new(&doc, "x", rest, BTreeMap::new(), 0.0).unwrap();
        let boundary = f64::from(0.9_f32 * 3.0);
        assert!(play.styles_at(boundary).unwrap().contains_key("opacity"));
        assert!(play.next_wake(boundary).is_zero());
        assert!(play.styles_at(2.71).unwrap().is_empty());
        assert!(!play.next_wake(2.71).is_zero());
        let rest = BTreeMap::from([
            ("animation".into(), "fade 1s infinite".into()),
            ("opacity".into(), "1 !important".into()),
        ]);
        assert_eq!(Playback::new(&doc, "x", rest, BTreeMap::new(), 0.0), Err(Silent::ImportantStyles));
    }
}
