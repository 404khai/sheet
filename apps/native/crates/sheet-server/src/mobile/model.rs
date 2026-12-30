//! A transient representation of visible mobile screens, consumed only by exporters.

pub(super) struct Design {
    pub screens: Vec<Screen>,
    pub chooser: bool,
}

pub(super) struct Screen {
    pub name: String,
    pub width: f32,
    pub safe_top: f32,
    pub safe_bottom: f32,
    pub presentation: String,
    pub scenes: Vec<Scene>,
}

#[derive(Default)]
pub(super) struct Scene {
    pub layers: Vec<Layer>,
    /// Timers belong to the screen visit, even after their layer disappears.
    pub timers: std::collections::BTreeMap<String, Handler>,
    /// Space already reserved by an imported phone mockup.
    pub top_inset: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Kind {
    #[default]
    Box,
    Scroll,
    Strip,
    Text,
    Field,
    Switch,
    Checkbox,
    Radio,
    Range,
}

#[derive(Default)]
pub(super) struct Layer {
    pub key: String,
    pub kind: Kind,
    pub name: String,
    pub role: &'static str,
    pub resize_mode: &'static str,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub children: Vec<usize>,
    pub content_width: f32,
    pub content_height: f32,
    pub text: String,
    pub label: String,
    pub image: String,
    pub disabled: bool,
    pub field: Option<Box<Field>>,
    pub font: Option<Font>,
    pub paint: Surface,
    pub press: Handler,
}

#[derive(Default)]
pub(super) struct Handler {
    pub next: Option<usize>,
    pub route: Option<usize>,
    pub back: bool,
    pub link: String,
    pub delay: u32,
    /// Explicit checked-attribute writes, in the order the interaction makes them.
    pub radio_changes: Vec<(String, bool)>,
}

#[derive(Default)]
pub(super) struct Field {
    pub input: String,
    pub placeholder: String,
    pub group: String,
    pub checked: bool,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub number: f64,
    pub tint: u32,
    pub pad_x: f32,
    pub pad_y: f32,
}

pub(super) struct Inline {
    pub style: sheet_layout::TextSpan,
    pub link: Option<String>,
}

pub(super) struct Font {
    pub ink: u32,
    pub size: f32,
    pub leading: f32,
    pub spacing: f32,
    pub weight: f32,
    pub italic: bool,
    pub align: &'static str,
    pub family: &'static str,
    pub spans: Vec<Inline>,
    pub lines: Option<u32>,
    pub underline: bool,
    pub overline: bool,
    pub strike: bool,
    pub rtl: bool,
}

#[derive(Default)]
pub(super) struct Surface {
    pub corners: [f32; 4],
    pub borders: [f32; 4],
    pub strokes: [u32; 4],
    pub matrix: Option<[f32; 6]>,
    pub shadow_x: f32,
    pub spread: f32,
    pub stops: Vec<(f32, u32)>,
    pub fill: u32,
    pub background: u32,
    pub angle: Option<f32>,
    pub opacity: Option<f32>,
    pub shadow: u32,
    pub shadow_y: f32,
    pub blur: f32,
    pub clip: bool,
    pub material: &'static str,
    pub dark: bool,
}
