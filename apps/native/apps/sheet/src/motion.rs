//! The inspector's Motion fields: the `transition` and `animation` shorthands split into the
//! parts a person edits (property or name, duration, easing, delay, iterations) and joined back.
//!
//! Only the first comma-separated layer is edited; other layers, and the parts the fields don't
//! show (`alternate`, `forwards`, `paused`), are kept as they were.

use std::collections::BTreeMap;

use sheet_css::tokens::{split_once_top, split_top, split_ws};

mod related;
pub(crate) use related::{Effect, Related};

pub(crate) fn priority(value: &str) -> (&str, bool) {
    let value = value.trim();
    if let Some((value, suffix)) = split_once_top(value, '!')
        && suffix.trim().eq_ignore_ascii_case("important")
    {
        return (value.trim_end(), true);
    }
    (value, false)
}

/// One of the two motion shorthands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Transition,
    Animation,
}

/// The fields one shorthand shows, in order.
pub const TRANSITION_PARTS: [&str; 4] = ["property", "duration", "easing", "delay"];
pub const ANIMATION_PARTS: [&str; 5] = ["name", "duration", "easing", "iterations", "delay"];

const EASINGS: [&str; 7] = ["ease", "ease-in", "ease-out", "ease-in-out", "linear", "step-start", "step-end"];
const ANIMATION_KEYWORDS: [&str; 10] = ["normal", "reverse", "alternate", "alternate-reverse", "forwards", "backwards", "both", "running", "paused", "none"];

/// The first layer of a shorthand, split; `rest` holds the layers after it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    /// Indexed as the shorthand's parts list.
    pub parts: Vec<String>,
    /// Keywords no field shows, kept in order.
    pub extra: Vec<String>,
    pub rest: Option<String>,
    pub important: bool,
    priorities: Option<Vec<bool>>,
    following: Vec<Layer>,
}

impl Layer {
    fn active(&self, motion: Motion) -> bool {
        let name = &self.parts[0];
        !name.eq_ignore_ascii_case("none") && (motion == Motion::Transition || !name.is_empty())
    }
}

impl Motion {
    pub fn property(self) -> &'static str {
        match self {
            Motion::Transition => "transition",
            Motion::Animation => "animation",
        }
    }

    pub fn parts(self) -> &'static [&'static str] {
        match self {
            Motion::Transition => &TRANSITION_PARTS,
            Motion::Animation => &ANIMATION_PARTS,
        }
    }

    /// Whether part `index` is a time (duration or delay).
    pub fn is_time(self, index: usize) -> bool {
        self.index("duration") == Some(index) || self.index("delay") == Some(index)
    }

    /// The part index of field `part`, as in `duration`.
    pub fn index(self, part: &str) -> Option<usize> {
        self.parts().iter().position(|p| *p == part)
    }

    pub fn parse(self, value: &str) -> Layer {
        let (value, important) = priority(value);
        let (first, rest) = split_once_top(value, ',').map_or((value, None), |(first, rest)| (first, Some(rest.trim())));
        let mut layer = Layer { parts: vec![String::new(); self.parts().len()], rest: rest.map(str::to_owned), important, ..Layer::default() };
        let dur = self.index("duration").unwrap_or(1);
        let delay = self.index("delay").unwrap_or(3);
        let easing = self.index("easing").unwrap_or(2);
        for token in split_ws(first).into_iter().map(str::to_owned) {
            let lower = token.to_ascii_lowercase();
            if is_time(&lower) {
                let at = if layer.parts[dur].is_empty() { dur } else { delay };
                layer.parts[at] = token;
            } else if is_easing(&lower) {
                layer.parts[easing] = token;
            } else if self == Motion::Animation && (lower == "infinite" || lower.parse::<f32>().is_ok()) {
                layer.parts[self.index("iterations").unwrap_or(3)] = token;
            } else if (self == Motion::Animation && ANIMATION_KEYWORDS.contains(&lower.as_str()))
                || (self == Motion::Transition && matches!(lower.as_str(), "normal" | "allow-discrete"))
            {
                layer.extra.push(token);
            } else {
                layer.parts[0] = token;
            }
        }
        layer
    }

    /// The longhands, indexed as [`Motion::parts`].
    pub fn longhands(self) -> &'static [&'static str] {
        match self {
            Motion::Transition => &["transition-property", "transition-duration", "transition-timing-function", "transition-delay"],
            Motion::Animation => &["animation-name", "animation-duration", "animation-timing-function", "animation-iteration-count", "animation-delay"],
        }
    }

    pub fn extra_longhands(self) -> &'static [(&'static str, &'static [&'static str])] {
        match self {
            Motion::Transition => &[("transition-behavior", &["normal", "allow-discrete"])],
            Motion::Animation => &[
                ("animation-direction", &["normal", "reverse", "alternate", "alternate-reverse"]),
                ("animation-fill-mode", &["none", "forwards", "backwards", "both"]),
                ("animation-play-state", &["running", "paused"]),
            ],
        }
    }

    /// Every comma-separated layer of `value`, with a shared declaration priority.
    pub fn layers(self, value: &str) -> Vec<Layer> {
        let (value, important) = priority(value);
        split_top(value, ',').into_iter().map(|part| Layer { important, ..self.parse(part) }).collect()
    }

    /// Resolve comma-separated longhands by index, repeating short lists as CSS does.
    pub fn effective_layers(self, decls: &BTreeMap<String, String>) -> Vec<Layer> {
        self.resolved_layers(decls).into_iter().filter(|layer| layer.active(self)).collect()
    }

    fn resolved_layers(self, decls: &BTreeMap<String, String>) -> Vec<Layer> {
        let extras = self.extra_longhands();
        let shortcode = decls.get(self.property());
        let overrides: Vec<_> = self.longhands().iter().copied().chain(extras.iter().map(|(key, _)| *key)).map(|key| {
            decls.get(key).map(|v| {
                let (v, important) = priority(v);
                (split_top(v, ','), important)
            })
        }).collect();
        if shortcode.is_none() && overrides.iter().all(Option::is_none) {
            return Vec::new();
        }
        let shorthand = shortcode.map_or_else(|| vec![self.parse("")], |value| self.layers(value));
        let shorthand_important = shorthand[0].important;
        let wins = |important: bool| important || !shorthand_important;
        let count = overrides[0].as_ref().filter(|(_, important)| wins(*important)).map_or(shorthand.len(), |(values, _)| values.len());
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let mut layer = shorthand[i % shorthand.len()].clone();
            let mut priorities = vec![shorthand_important; overrides.len()];
            for (part, value) in overrides.iter().enumerate() {
                let Some((values, important)) = value.as_ref().filter(|(_, important)| wins(*important)) else { continue };
                priorities[part] = *important;
                let v = values[i % values.len()].trim().to_owned();
                if let Some(field) = layer.parts.get_mut(part) {
                    *field = v;
                } else {
                    let (_, keywords) = extras[part - self.longhands().len()];
                    layer.extra.retain(|word| !keywords.iter().any(|keyword| word.eq_ignore_ascii_case(keyword)));
                    layer.extra.push(v);
                }
            }
            layer.important = priorities.contains(&true);
            if layer.important && priorities.contains(&false) {
                layer.priorities = Some(priorities);
            }
            out.push(layer);
        }
        out
    }

    /// The first active layer for the inspector, carrying the other layers through edits.
    pub fn effective(self, decls: &BTreeMap<String, String>) -> Option<Layer> {
        if let Some(value) = decls.get(self.property())
            && self.longhands().iter().chain(self.extra_longhands().iter().map(|(key, _)| key)).all(|key| !decls.contains_key(*key))
        {
            let first = self.parse(value);
            if first.active(self) {
                return Some(first);
            }
        }
        let mut layers = self.resolved_layers(decls).into_iter();
        let mut first = layers.find(|layer| layer.active(self))?;
        first.following = layers.collect();
        let remaining: Vec<_> = first.following.iter().map(|layer| self.join_value(layer).unwrap_or_else(|| "none".into())).collect();
        first.rest = (!remaining.is_empty()).then(|| remaining.join(", "));
        Some(first)
    }

    /// Writes a shorthand for uniform priority and individual declarations for mixed priority.
    pub fn declarations(self, layer: &Layer) -> BTreeMap<String, Option<String>> {
        let Some(priorities) = &layer.priorities else {
            return BTreeMap::from([(self.property().to_owned(), self.join(layer))]);
        };
        let defaults: &[&str] = match self {
            Motion::Transition => &["all", "0s", "ease", "0s"],
            Motion::Animation => &["none", "0s", "ease", "1", "0s"],
        };
        let properties = self.longhands().iter().zip(defaults).enumerate().map(|(i, (&key, &default))| (key, default, Some(i), &[][..]));
        let extras = self.extra_longhands().iter().map(|&(key, values)| (key, values[0], None, values));
        properties.chain(extras).zip(priorities).map(|((key, default, part, keywords), important)| {
            let values = std::iter::once(layer).chain(&layer.following).map(|layer| {
                let value = match part {
                    Some(i) => layer.parts[i].trim(),
                    None => layer.extra.iter().find(|value| keywords.iter().any(|keyword| value.eq_ignore_ascii_case(keyword))).map_or(default, String::as_str),
                };
                if value.is_empty() { default.to_owned() }
                else if part.is_some_and(|i| self.is_time(i)) && value.parse::<f32>().is_ok() { format!("{value}ms") }
                else { value.to_owned() }
            }).collect::<Vec<_>>();
            let value = if self == Motion::Transition && part == Some(0) {
                values.join(", ")
            } else if self == Motion::Transition && layer.parts[0].contains(',') {
                // The edited first layer may cover several properties. Repeat its timing
                // once per property before the timing for the remaining layers.
                let repeats = split_top(&layer.parts[0], ',').len();
                std::iter::repeat_n(values[0].as_str(), repeats).chain(values[1..].iter().map(String::as_str)).collect::<Vec<_>>().join(", ")
            } else {
                values.join(", ")
            };
            (key.to_owned(), Some(if *important { format!("{value} !important") } else { value }))
        }).collect()
    }

    /// The shorthand for `layer`, or `None` when its fields are all empty. A bare number is
    /// milliseconds; a delay with no duration gets `0s`, since CSS reads the first time as the
    /// duration. A transition covering a list of properties becomes one layer for each.
    pub fn join(self, layer: &Layer) -> Option<String> {
        self.join_value(layer).map(|mut value| {
            if layer.important {
                value.push_str(" !important");
            }
            value
        })
    }

    fn join_value(self, layer: &Layer) -> Option<String> {
        if self == Motion::Transition && layer.parts[0].contains(',') {
            let joined: Vec<String> = layer.parts[0].split(',').map(str::trim).filter(|p| !p.is_empty()).filter_map(|p| {
                let mut one = layer.clone();
                one.parts[0] = p.to_owned();
                one.rest = None;
                self.join_value(&one)
            }).collect();
            let mut all = joined.join(", ");
            if let Some(rest) = &layer.rest {
                all = format!("{all}, {rest}");
            }
            return (!all.is_empty()).then_some(all);
        }
        let dur = self.index("duration").unwrap_or(1);
        let delay = self.index("delay").unwrap_or(3);
        let mut parts: Vec<String> = layer.parts.iter().map(|p| p.trim().to_owned()).collect();
        for at in [dur, delay] {
            if parts[at].parse::<f32>().is_ok() {
                parts[at] = format!("{}ms", parts[at]);
            }
        }
        if parts[dur].is_empty() && !parts[delay].is_empty() {
            parts[dur] = "0s".into();
        }
        let mut words: Vec<&str> = parts.iter().map(String::as_str).filter(|p| !p.is_empty()).collect();
        words.extend(layer.extra.iter().map(String::as_str));
        if words.is_empty() {
            return layer.rest.clone();
        }
        let first = words.join(" ");
        Some(match &layer.rest {
            Some(rest) => format!("{first}, {rest}"),
            None => first,
        })
    }

    /// `value` with part `index` set to `part`.
    pub fn with_part(self, value: &str, index: usize, part: &str) -> Option<String> {
        let mut layer = self.parse(value);
        if let Some(p) = layer.parts.get_mut(index) {
            *p = part.trim().to_owned();
        }
        self.join(&layer)
    }
}

/// The properties a transition commonly covers, as the Property menu lists them.
pub const PROPERTIES: [(&str, &str); 8] = [
    ("all", "All"),
    ("opacity", "Opacity"),
    ("transform", "Transform"),
    ("background-color", "Background"),
    ("color", "Text colour"),
    ("border-color", "Border colour"),
    ("box-shadow", "Shadow"),
    ("filter", "Filter"),
];

/// Named timing functions, as the Easing menu lists them.
pub const EASINGS_MENU: [(&str, &str); 9] = [
    ("linear", "Linear"),
    ("ease", "Ease"),
    ("ease-in", "Ease in"),
    ("ease-out", "Ease out"),
    ("ease-in-out", "Ease in out"),
    ("cubic-bezier(0.4, 0, 0.2, 1)", "Standard"),
    ("cubic-bezier(0.16, 1, 0.3, 1)", "Expo out"),
    ("cubic-bezier(0.34, 1.56, 0.64, 1)", "Back out"),
    ("steps(4)", "Steps"),
];

/// How many times an animation runs, as the Repeat menu lists them.
pub const REPEATS: [(&str, &str); 4] = [("1", "Once"), ("2", "Twice"), ("3", "3 times"), ("infinite", "Forever")];

/// What a menu shows for `value`: its name, or the value itself when no name fits.
pub fn title_of(menu: &[(&'static str, &'static str)], value: &str, empty: &'static str) -> String {
    let v = value.trim();
    if v.is_empty() {
        return crate::i18n::text(empty).to_owned();
    }
    let squash = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    if let Some((_, t)) = menu.iter().find(|(css, _)| squash(css) == squash(v)) {
        return crate::i18n::text(t).to_owned();
    }
    if v.starts_with("cubic-bezier(") {
        // Tailwind's `ease-*` curves, by the names Tailwind gives them.
        const TAILWIND: [(&str, &str); 3] = [("cubic-bezier(0,0,0.2,1)", "Ease out"), ("cubic-bezier(0.4,0,1,1)", "Ease in"), ("cubic-bezier(0.4,0,0.6,1)", "Ease in out")];
        return TAILWIND.iter().find(|(css, _)| *css == squash(v)).map_or(tr!("Custom curve"), |(_, t)| crate::i18n::text(t)).to_owned();
    }
    // A property list, as Tailwind's `transition` writes it.
    if !v.contains('(') && v.contains(',') {
        return tr!("{{0}} properties", v.split(',').filter(|p| !p.trim().is_empty()).count());
    }
    v.to_owned()
}

/// A ready-made animation: its `@keyframes` blocks and the timing it starts with.
pub struct Preset {
    pub name: &'static str,
    pub title: &'static str,
    pub frames: &'static [(&'static str, &'static [(&'static str, &'static str)])],
    /// Duration, easing and repeat, as the shorthand writes them.
    pub timing: &'static str,
}

pub const PRESETS: [Preset; 6] = [
    Preset { name: "fade-in", title: "Fade in", frames: &[("from", &[("opacity", "0")]), ("to", &[("opacity", "1")])], timing: "400ms ease-out" },
    Preset { name: "slide-up", title: "Slide up", frames: &[("from", &[("opacity", "0"), ("transform", "translateY(16px)")]), ("to", &[("opacity", "1"), ("transform", "translateY(0px)")])], timing: "500ms cubic-bezier(0.16, 1, 0.3, 1)" },
    Preset { name: "scale-in", title: "Scale in", frames: &[("from", &[("opacity", "0"), ("transform", "scale(0.92)")]), ("to", &[("opacity", "1"), ("transform", "scale(1)")])], timing: "400ms cubic-bezier(0.34, 1.56, 0.64, 1)" },
    Preset { name: "breathe", title: "Breathe", frames: &[("0%, 100%", &[("transform", "scale(1)")]), ("50%", &[("transform", "scale(1.06)")])], timing: "1200ms ease-in-out infinite" },
    Preset { name: "float", title: "Float", frames: &[("0%, 100%", &[("transform", "translateY(0px)")]), ("50%", &[("transform", "translateY(-6px)")])], timing: "2400ms ease-in-out infinite" },
    Preset { name: "spin", title: "Spin", frames: &[("from", &[("transform", "rotate(0deg)")]), ("to", &[("transform", "rotate(360deg)")])], timing: "1000ms linear infinite" },
];

/// A time as the scrub fields show it: whole milliseconds, with no unit.
pub fn as_ms(css: &str) -> String {
    match crate::playback::seconds(css) {
        Some(s) if !css.trim().is_empty() => format!("{}", (s * 1000.0).round()),
        _ => css.trim().to_owned(),
    }
}

fn is_time(token: &str) -> bool {
    let n = token.strip_suffix("ms").or_else(|| token.strip_suffix('s'));
    n.is_some_and(|n| n.parse::<f32>().is_ok())
}

fn is_easing(token: &str) -> bool {
    EASINGS.contains(&token) || ["cubic-bezier(", "steps(", "linear("].iter().any(|f| token.starts_with(f))
}
