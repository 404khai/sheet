//! A lens samples the artwork already painted at its position in the display list.
//! The editor, paired browser and image captures all use the same compositor.

use rune::compose::{Compositor, DeviceKey, EffectSlot, Frame};
use rune::render::{EffectPhase, EffectSite};
use rune::{El, wgpu};
use rune_fx::{Fx, FxFrame, FxOptions, FxRenderer, FxSlot, LensParams, Shape, rgb};
use sheet_model::material::Material;

mod color;
pub(crate) use color::{apply as filter, composite, save};
#[cfg(test)]
pub(crate) use color::shader_source;

const CHROME: u32 = 0x4c45;
const DESIGN: u32 = 0x5347;
pub(crate) const FOREGROUND: u32 = 0x5346;

/// The editor's own macOS controls carry their frost, veil, shade and bevel in the slot.
pub fn chrome(e: El, data: [f32; 4]) -> El {
    e.effect(CHROME).effect_data(data).effect_backdrop(true).effect_backdrop_bounded(true).effect_bleed(64.)
}

/// Rune emits this slot after backdrop blur and before the box's tint, border and
/// contents. Applying opacity here keeps a translucent lens out of its own empty layer.
pub(crate) fn design(e: El, material: Material, w: f32, h: f32) -> El {
    let bevel = (w.min(h) * 0.38).clamp(2., 16.);
    slot(e, bevel, if material.dark { 0.1 } else { 1. }, 0.)
}

/// The compositor selects a blur implementation for the active device.
pub(crate) fn frost(e: El, sigma: f32) -> El {
    slot(e, 0., 1., sigma)
}

fn slot(e: El, bevel: f32, shade: f32, frost: f32) -> El {
    let frost = frost.min(64.);
    e.effect(DESIGN)
        .effect_data([frost, 0., shade, bevel])
        .effect_applies_opacity(true)
        .effect_backdrop(true)
        .effect_backdrop_bounded(true)
        .effect_bleed(bevel + 3. + frost * 3.)
        .effect_backdrop_coalesce(true)
}

fn lens(slot: &EffectSlot<'_>) -> LensParams {
    let [frost, veil, shade, bevel] = slot.data;
    let g = (shade * 255.).round() as u32;
    let design = slot.mark == DESIGN;
    // At zero presence Rune still samples the blur pyramid, without the
    // lens's saturation boost or tone curve. CSS supplies those color steps.
    let blur_only = design && bevel == 0.;
    let rim = match (design, shade >= 0.85) {
        (true, _) if bevel == 0. => 0.,
        (true, true) => 1.25,
        (true, false) => 0.85,
        (false, true) => 0.7,
        (false, false) => 0.38,
    };
    LensParams {
        bevel,
        depth: bevel * if design { 0.95 } else { 0.6 },
        dispersion: 0.08,
        magnification: 1.0,
        presence: if blur_only { 0. } else { 1. },
        frost: if blur_only { 1. } else { frost },
        frost_sigma: if blur_only { frost } else { LensParams::DEFAULT_FROST_SIGMA },
        shadow: 0.0,
        rim,
        tint: rgb((g << 16) | (g << 8) | g),
        tint_amount: 0.0,
        veil,
        preserve_backdrop_alpha: true,
        ..Default::default()
    }
}

fn shape(slot: &EffectSlot<'_>) -> Shape {
    let [x, y, w, h] = slot.rect.map(|v| v / slot.scale);
    let radius = slot.instance.radii.iter().map(|v| v.abs()).fold(0.0, f32::max) / slot.scale;
    Shape::rounded(x, y, w, h, radius)
}

#[derive(Default)]
pub struct GlassCompositor {
    key: Option<(DeviceKey, wgpu::TextureFormat)>,
    fx: Option<FxRenderer>,
    colors: color::Colors,
    active: bool,
}

impl<S: 'static> Compositor<S> for GlassCompositor {
    fn animating(&self) -> bool { false }
    fn supports_cpu(&self) -> bool { true }
    fn partial_frames(&self) -> bool { true }
    fn draws_own(&self) -> bool { self.active }

    fn release_gpu(&mut self) {
        *self = Self::default();
    }

    fn render(&mut self, frame: &mut Frame<'_, S>) {
        self.render_with_limits(frame, &frame.device.limits());
    }
}

impl GlassCompositor {
    pub(crate) fn render_with_limits<S: 'static>(&mut self, frame: &mut Frame<'_, S>, limits: &wgpu::Limits) {
        // All our effects use bounded copies. The empty side table lets normal frames
        // take Rune's default path without even scanning the display list.
        self.active = false;
        if frame.rt.effect_backdrops().is_empty() || frame.rt.system_reduced_transparency() {
            frame.draw_ui();
            return;
        }
        let key = (frame.device_key(), frame.format);
        if self.key != Some(key) {
            self.fx = None;
            self.colors = color::Colors::default();
            self.key = Some(key);
        }
        let (device, queue, size, format) = (frame.device, frame.queue, frame.size, frame.format);
        let mut at = Vec::new();
        let mut layers = Vec::new();
        let mut placements = Vec::new();
        let lenses = rune_fx::fx_support(limits).is_ok();
        let mut colors = self.colors.begin_frame(limits);
        for slot in frame.rt.effect_slots().filter(|slot| slot.scale > 0.0) {
            if slot.mark == color::MARK { colors.record(&slot); continue; }
            if !matches!(slot.mark, DESIGN | CHROME) { continue; }
            // Rune's lens requires storage buffers and a single corner radius.
            // The fallback samples the same backdrop with all four radii.
            let frost = slot.mark == DESIGN && slot.data[3] == 0. && slot.data[0] > 0.;
            let radii = slot.instance.radii;
            if frost && (!lenses || radii != [radii[0]; 4]) {
                colors.frost(slot.index);
                continue;
            }
            if !lenses { continue; }
            let mut layer = Fx::lens(lens(&slot)).on(shape(&slot));
            layer.opacity = slot.opacity;
            at.push(slot.index);
            layers.push(layer);
            placements.push(FxSlot::default().scale(slot.scale).clip(slot.instance.clip, slot.instance.fade));
        }
        if layers.is_empty() && colors.is_empty() {
            frame.draw_ui();
            return;
        }
        self.active = true;
        let clear = frame.rt.core().clear_color_for([size.0 as f32, size.1 as f32]);
        frame.prepare_ui();
        if !layers.is_empty() {
            let fx = self.fx.get_or_insert_with(|| {
                let mut fx = FxRenderer::new(device, format, FxOptions { dither: true });
                fx.add_format(device, frame.ui.layer_format());
                fx
            });
            fx.set_srgb_blend(frame.rt.srgb_blend());
            fx.set_fade_stops(frame.rt.fade_stops());
            fx.prepare_with_encoder(
                device,
                queue,
                frame.encoder,
                &FxFrame { viewport: [size.0, size.1], scale: 1.0, layers: &layers, backdrop: None, sources: &[] },
                &placements,
            );
        }
        frame.ui.draw_with_backdrop(frame.encoder, frame.target, clear, &mut |phase, site: &EffectSite<'_>| {
            let Some(backdrop) = site.backdrop else { return };
            if let Some(run) = colors.get(site.index) {
                let foreground = if site.opacity < 1. {
                    color::foreground(frame.ui, frame.rt.instances(), site.index)
                } else { None };
                self.colors.render(device, queue, phase, site, foreground, run);
                return;
            }
            let Some(fx) = &mut self.fx else { return };
            let Ok(k) = at.binary_search(&site.index) else { return };
            match phase {
                EffectPhase::Backdrop(enc) => {
                    fx.blur_backdrop(device, queue, enc, backdrop, k);
                }
                EffectPhase::Draw(pass) => fx.draw_layer_in(pass, site.format, site.origin, k),
            }
        });
    }
}
