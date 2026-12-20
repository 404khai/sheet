//! Sidebar widths are preferences. Only the displayed widths follow the window size.

use rune::{Cursor, Drag, El, Phase, Tx, el};

use super::GUTTER;
use crate::App;
use crate::settings::{INSPECTOR_W, LAYERS_W, Prefs};
use crate::theme::Theme;

const MIN_LAYERS: f32 = 240.0; // Two asset tiles, their gap and the panel padding.
const MIN_INSPECTOR: f32 = 272.0;
const MAX_WIDTH: f32 = 480.0;
pub(super) const MIN_CANVAS: f32 = 306.0 + 2.0 * 8.0; // Toolbar and its padding.

pub(super) struct Layout {
    pub layers: Option<f32>,
    pub inspector: Option<f32>,
    pub single_panel: bool,
    pub canvas: f32,
}

impl Layout {
    pub fn new(width: f32, prefs: &Prefs, layers: bool, inspector: bool, prefer_layers: bool) -> Self {
        // Keep the breakpoint independent of a drag. Enlarging a panel must never hide its neighbour.
        let single_panel = inspector && width < LAYERS_W + INSPECTOR_W + 4.0 * GUTTER + 480.0;
        let layers = layers && (!single_panel || prefer_layers);
        let inspector = inspector && !(single_panel && layers);
        let inner = width - 2.0 * GUTTER - if layers { GUTTER } else { 0.0 } - if inspector { GUTTER } else { 0.0 };
        let budget = (inner - MIN_CANVAS).floor();
        let inspector = inspector.then(|| {
            let limit = budget - if layers { MIN_LAYERS } else { 0.0 };
            prefs.inspector_w.clamp(MIN_INSPECTOR, limit.clamp(MIN_INSPECTOR, MAX_WIDTH))
        });
        let layers = layers.then(|| {
            let limit = budget - inspector.unwrap_or_default();
            prefs.layers_w.clamp(MIN_LAYERS, limit.clamp(MIN_LAYERS, MAX_WIDTH))
        });
        let canvas = inner - layers.unwrap_or_default() - inspector.unwrap_or_default();
        Self { layers, inspector, single_panel, canvas }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Sidebar {
    Layers,
    Inspector,
}

impl Sidebar {
    fn preference(self, prefs: &mut Prefs) -> &mut f32 {
        match self {
            Self::Layers => &mut prefs.layers_w,
            Self::Inspector => &mut prefs.inspector_w,
        }
    }

    pub fn divider(self, t: &Theme, width: f32, canvas: f32) -> El {
        let (key, label, min, direction) = match self {
            Self::Layers => ("layers/resize", "Resize layers panel", MIN_LAYERS, 1.0),
            Self::Inspector => ("inspector/resize", "Resize inspector", MIN_INSPECTOR, -1.0),
        };
        let max = (width + canvas - MIN_CANVAS).floor().clamp(min, MAX_WIDTH);
        // The Mac canvas already has a rim. Reveal its resize grip on hover.
        let rule = if cfg!(target_os = "macos") {
            el().size(3., 42.).radius(1.5)
        } else {
            el().w(1.0).h_full().fill(t.ink.alpha(if t.dark { 0.17 } else { 0.12 }))
        }.group_fill(t.ink.alpha(0.36)).group_press().press(t.selection);
        el().key(key).w(GUTTER).h_full().py(6.0).center().hit().cursor(Cursor::ResizeEw)
            .label(label).hover_group_pointer().press_group().child(rule)
            .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
                if d.phase == Phase::Down {
                    // The visible width is the drag origin. Escape restores the unclipped preference.
                    d.set_data_xy([width, *self.preference(&mut s.prefs)]);
                    tx.live_only();
                    return;
                }
                let [from, saved] = d.data_xy();
                let next = (from + direction * d.dx.round()).clamp(min, max);
                if d.cancelled() || next == from {
                    *self.preference(&mut s.prefs) = saved;
                } else if d.phase == Phase::Up {
                    s.set_prefs(|p| *self.preference(p) = next);
                } else {
                    let pref = self.preference(&mut s.prefs);
                    if *pref == next {
                        tx.live_only();
                    } else {
                        *pref = next;
                    }
                }
            })
    }
}
