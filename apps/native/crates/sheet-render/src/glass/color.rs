//! Ordered CSS backdrop filters and the uniform-buffer frost fallback.
//! A chain has one bounded backdrop copy. Intermediate passes alternate
//! between two local textures. Only the last one paints into the UI.

use rune::compose::EffectSlot;
use rune::render::{EffectPhase, EffectSite};
use rune::{ColorMatrix, El, wgpu};
use sheet_css::paint::{ColorFilter, FilterOp};

pub(super) const MARK: u32 = 0x5343;

const SAVE: f32 = 9.;
const COMPOSITE: f32 = 10.;

// These slots must be separate splits. All of a lens's passes are consecutive
// siblings in one target, and nested foreground layers render before them.
pub(crate) fn save(e: El) -> El {
    e.effect(MARK).effect_data([SAVE, 0., 0., 0.]).effect_backdrop(true).effect_backdrop_bounded(true)
}

pub(crate) fn composite(e: El) -> El {
    e.effect(MARK).effect_data([COMPOSITE, 0., 0., 0.]).effect_backdrop(true)
        .effect_backdrop_bounded(true).effect_applies_opacity(true)
}

// The retained display list carries one function per slot. Only the last
// requests a backdrop. Multi-pass chains cannot share a split with another
// chain, since Rune prepares every slot of a batch before drawing any of them.
pub(crate) fn apply(e: El, step: FilterOp, index: usize, last: bool, bleed: f32) -> El {
    use ColorFilter::*;
    let (kind, amount) = match step {
        FilterOp::Blur(v) => (8., v),
        FilterOp::DropShadow(_) => return e,
        FilterOp::Color(color) => match color {
            Brightness(v) => (0., v), Contrast(v) => (1., v), Saturate(v) => (2., v), Grayscale(v) => (3., v),
            Sepia(v) => (4., v), Invert(v) => (5., v), Opacity(v) => (6., v), HueRotate(v) => (7., v),
        },
    };
    let e = e.effect(MARK).effect_data([kind, amount, index as f32, 0.]).effect_applies_opacity(true);
    if !last { return e; }
    e.effect_backdrop(true).effect_backdrop_bounded(true).effect_bleed(bleed)
        .effect_backdrop_coalesce(bleed == 0. && index < UNIFORM_STEPS)
}

// Ten vec4s of geometry and flags followed by three rows per matrix.
// On devices without storage buffers the array must fit a 16 KiB uniform.
const HEADER: u64 = 10 * 16;
const MATRIX: u64 = 3 * 16;
const UNIFORM_STEPS: usize = ((16 * 1024 - HEADER) / MATRIX) as usize;

pub(super) enum Filter {
    Color(Vec<ColorMatrix>),
    Blur([f32; 2]),
    Frost,
    Save,
    Composite,
}

#[derive(Default)]
pub(super) struct Runs {
    limit: usize,
    pending: Vec<Filter>,
    next: usize,
    layers: Vec<(u32, Vec<Filter>)>,
}

impl Runs {
    pub fn record(&mut self, slot: &EffectSlot<'_>) {
        use ColorFilter::*;
        let [kind, v, index, _] = slot.data;
        if kind == SAVE || kind == COMPOSITE {
            let step = if kind == SAVE { Filter::Save } else { Filter::Composite };
            self.layers.push((slot.index, vec![step]));
            return;
        }
        if self.next != index as usize { self.pending.clear(); }
        self.next = index as usize + 1;
        if kind == 8. {
            self.pending.push(Filter::Blur([v, 0.]));
            self.pending.push(Filter::Blur([0., v]));
        } else {
            let color = match kind as u8 {
                0 => Brightness(v), 1 => Contrast(v), 2 => Saturate(v), 3 => Grayscale(v),
                4 => Sepia(v), 5 => Invert(v), 6 => Opacity(v), _ => HueRotate(v),
            };
            if !matches!(self.pending.last(), Some(Filter::Color(m)) if m.len() < self.limit) {
                self.pending.push(Filter::Color(Vec::new()));
            }
            if let Some(Filter::Color(steps)) = self.pending.last_mut() {
                crate::paint::effect::push_color(steps, color);
            }
        }
        if slot.backdrop {
            self.layers.push((slot.index, std::mem::take(&mut self.pending)));
            self.next = 0;
        }
    }

    pub fn frost(&mut self, index: u32) { self.layers.push((index, vec![Filter::Frost])); }

    pub fn is_empty(&self) -> bool { self.layers.is_empty() }

    pub fn get(&self, index: u32) -> Option<&[Filter]> {
        let i = self.layers.binary_search_by_key(&index, |layer| layer.0).ok()?;
        Some(&self.layers[i].1)
    }
}

// Stratify a Gaussian disk by radius. Each offset and its quarter turns
// form a symmetric group, so even a wide blur has a fixed sampling cost.
const FROST_GROUPS: usize = 16;
static FROST: std::sync::LazyLock<[[f32; 4]; FROST_GROUPS]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|i| {
        let fraction = (i as f32 + 0.5) / FROST_GROUPS as f32;
        let r = (-2. * (1. - fraction).ln()).sqrt();
        let golden_angle = std::f32::consts::PI * (3. - 5_f32.sqrt());
        let (sin, cos) = ((i as f32 + 0.5) * golden_angle).sin_cos();
        [r * cos, r * sin, -r * sin, r * cos]
    })
});

// One separable Gaussian pass. Small kernels visit every texel. At higher
// zooms the samples span the same three sigmas with a bounded tap count.
fn gaussian([dx, dy]: [f32; 2], scale: f32) -> Vec<[f32; 4]> {
    let sigma = (dx + dy) * scale;
    let radius = (3. * sigma).ceil().max(1.);
    let count = radius.min(64.) as usize;
    let mut total = 0.;
    let mut rows = Vec::with_capacity(count + 1);
    for i in 0..=count {
        let distance = (radius * i as f32 / count as f32).round();
        let weight = (-0.5 * (distance / sigma).powi(2)).exp();
        total += if i == 0 { weight } else { weight * 2. };
        rows.push([if dx > 0. { distance } else { 0. }, if dy > 0. { distance } else { 0. }, weight, 0.]);
    }
    for row in &mut rows { row[2] /= total; }
    rows
}

pub(super) struct Foreground<'a> {
    view: &'a wgpu::TextureView,
    rect: [f32; 4],
}

// Rune emits a self-fading backdrop just before its own opacity layer.
// Only use a texture if both ends of that layer belong to this box. The
// renderer encodes the layer first, then composites it after our slot.
pub(super) fn foreground<'a>(ui: &'a rune::render::Renderer, slots: &[rune::render::Instance], at: u32) -> Option<Foreground<'a>> {
    use rune::render::layers::LayersFxSlotExt;
    let layers = ui.layers.fx.layers_ref()?;
    let i = layers.plan.binary_search_by_key(&(at + 1), |layer| layer.begin).ok()?;
    let last = layers.plan[i].end.checked_sub(1)? as usize;
    if slots.get(last)?.effect_mark()? != super::FOREGROUND { return None; }
    let rect = layers.planner.dispositions.get(i)?.rect();
    let view = &layers.targets.get(i)?.as_ref()?.view;
    Some(Foreground { view, rect })
}

struct Step<'a> {
    filter: &'a Filter,
    index: usize,
    final_pass: bool,
    foreground: Option<Foreground<'a>>,
}

// Screen coordinates in Rune's original backdrop, texture-local coordinates
// thereafter. Limit every sample to the part copied or written by this slot.
fn params(site: &EffectSite<'_>, step: &Step<'_>) -> Vec<[[u8; 4]; 4]> {
    let [x, y, w, h] = site.scissor.map(|v| v as f32);
    let [ox, oy] = site.origin;
    let (sx, sy) = if step.index == 0 { (ox.floor() + x, oy.floor() + y) } else { (0., 0.) };
    let offset = if !step.final_pass { [sx, sy] } else if step.index == 0 { [ox, oy] } else { [-x, -y] };
    let i = site.instance;
    let mut header = [
        i.rect, i.radii, i.clip, i.fade.map(f32::from_bits),
        [ox, oy, site.fade_stops[0], site.fade_stops[1]],
        [site.opacity, u8::from(site.srgb_blend) as f32, site.slant, 1.],
        [0., 0., 0., u8::from(step.final_pass) as f32],
        [sx, sy, sx + w - 1., sy + h - 1.],
        [offset[0], offset[1], 0., 0.],
        step.foreground.as_ref().map_or([0.; 4], |f| f.rect),
    ];
    let rows = match step.filter {
        Filter::Save | Filter::Composite => {
            if matches!(step.filter, Filter::Composite) { header[6][3] = 2.; }
            // A runtime-sized storage binding requires at least one row.
            vec![[0.; 4]]
        }
        Filter::Frost => {
            header[6][1] = FROST.len() as f32;
            let sigma = site.data[0] * site.scale;
            FROST.iter().map(|row| row.map(|v| v * sigma)).collect::<Vec<_>>()
        }
        Filter::Blur(axis) => {
            let kernel = gaussian(*axis, site.scale);
            header[6][2] = kernel.len() as f32;
            kernel
        }
        Filter::Color(matrices) => {
            // Only opacity changes alpha. The last column of the RGB rows
            // holds the constant bias.
            header[5][3] = matrices.iter().map(|m| m.to_rows()[3][3]).product();
            header[6][0] = matrices.len() as f32;
            matrices.iter().flat_map(|m| m.to_rows().into_iter().take(3)).map(|[r, g, b, _, bias]| [r, g, b, bias]).collect()
        }
    };
    header.into_iter().chain(rows).map(|row| row.map(f32::to_ne_bytes)).collect()
}

#[derive(Default)]
pub(super) struct Colors {
    pipelines: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    buffers: Vec<wgpu::Buffer>,
    used: usize,
    storage: bool,
    // Two alternating filter targets plus the original under a fading lens.
    scratch: [Option<wgpu::TextureView>; 3],
    saved: Option<([u32; 4], [f32; 2])>,
}

impl Colors {
    pub fn begin_frame(&mut self, limits: &wgpu::Limits) -> Runs {
        self.used = 0;
        self.saved = None;
        // A runtime-sized array keeps one-step filters small and preserves
        // every intermediate clamp even for long sequences.
        let bytes = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size);
        self.storage = limits.max_storage_buffers_per_shader_stage > 0 && bytes >= 16 * 1024;
        let limit = if self.storage { ((bytes - HEADER) / MATRIX) as usize } else { UNIFORM_STEPS };
        Runs { limit, ..Default::default() }
    }

    pub fn render(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, phase: EffectPhase<'_, '_>,
        site: &EffectSite<'_>, foreground: Option<Foreground<'_>>, filters: &[Filter],
    ) {
        let Some(backdrop) = site.backdrop else { return };
        let Some((last, before)) = filters.split_last() else { return };
        match phase {
            EffectPhase::Backdrop(encoder) => {
                let passes = if matches!(last, Filter::Save) { filters } else { before };
                let [_, _, w, h] = site.scissor;
                let format = self.scratch_format();
                for (index, filter) in passes.iter().enumerate() {
                    let slot = if matches!(filter, Filter::Save) {
                        self.saved = Some((site.scissor, site.origin));
                        2
                    } else { index % 2 };
                    let view = target(&mut self.scratch[slot], device, format, w, h);
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("backdrop intermediate"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view, depth_slice: None, resolve_target: None,
                            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                        })],
                        ..Default::default()
                    });
                    pass.set_scissor_rect(0, 0, w, h);
                    self.draw(device, queue, &mut pass, site, backdrop, Step { filter, index, final_pass: false, foreground: None });
                }
            }
            EffectPhase::Draw(pass) => {
                if matches!(last, Filter::Save) { return; }
                if matches!(last, Filter::Composite) && self.saved.take() != Some((site.scissor, site.origin)) { return; }
                self.draw(device, queue, pass, site, backdrop, Step { filter: last, index: before.len(), final_pass: true, foreground });
            }
        }
    }

    fn scratch_format(&self) -> wgpu::TextureFormat {
        if self.storage { wgpu::TextureFormat::Rgba16Float } else { wgpu::TextureFormat::Rgba8Unorm }
    }

    fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, pass: &mut wgpu::RenderPass<'_>,
        site: &EffectSite<'_>, backdrop: &wgpu::TextureView, step: Step<'_>,
    ) {
        let format = if step.final_pass { site.format } else { self.scratch_format() };
        let k = self.pipelines.iter().position(|p| p.0 == format).unwrap_or_else(|| {
            let (pipeline, layout) = pipeline(device, format, self.storage);
            self.pipelines.push((format, pipeline, layout));
            self.pipelines.len() - 1
        });
        let (_, pipeline, layout) = &self.pipelines[k];
        let data = params(site, &step);
        let input = if step.index == 0 { backdrop }
            else if let Some(view) = &self.scratch[(step.index - 1) % 2] { view } else { return };
        let original = if matches!(step.filter, Filter::Composite) {
            let Some(view) = &self.scratch[2] else { return };
            view
        } else { backdrop };
        let bytes = data.as_flattened().as_flattened();
        // Queue writes precede submission. Each draw in a frame needs its own
        // buffer, even when the backdrop texture can be reused.
        let (size, usage) = if self.storage {
            (bytes.len() as u64, wgpu::BufferUsages::STORAGE)
        } else {
            (HEADER + UNIFORM_STEPS as u64 * MATRIX, wgpu::BufferUsages::UNIFORM)
        };
        if self.buffers.get(self.used).is_none_or(|b| b.size() < size) {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("backdrop color"), size,
                usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
            });
            if let Some(old) = self.buffers.get_mut(self.used) { *old = buffer; }
            else { self.buffers.push(buffer); }
        }
        let buffer = &self.buffers[self.used];
        self.used += 1;
        queue.write_buffer(buffer, 0, bytes);
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("backdrop color"), layout, entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(original) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(input) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(step.foreground.map_or(backdrop, |f| f.view)) },
            ],
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn target<'a>(slot: &'a mut Option<wgpu::TextureView>, device: &wgpu::Device, format: wgpu::TextureFormat, w: u32, h: u32) -> &'a wgpu::TextureView {
    if slot.as_ref().is_some_and(|v| v.texture().width() < w || v.texture().height() < h) { *slot = None; }
    slot.get_or_insert_with(|| device.create_texture(&wgpu::TextureDescriptor {
        label: Some("backdrop intermediate"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    }).create_view(&Default::default()))
}

pub(crate) fn shader_source(storage: bool) -> String {
    let (space, length) = if storage {
        ("storage, read", String::new())
    } else {
        ("uniform", format!(", {}", 3 * UNIFORM_STEPS))
    };
    [rune::render::CLIP_WGSL, include_str!("color.wgsl")].join("\n")
        .replace("PARAM_SPACE", space).replace("ROW_COUNT", &length)
}

fn pipeline(device: &wgpu::Device, format: wgpu::TextureFormat, storage: bool) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    use wgpu::*;
    // A headless capture can be the first user of runtime WGSL.
    wgpu::register_wgsl_compiler();
    let label = Some("backdrop color");
    let ty = if storage { BufferBindingType::Storage { read_only: true } } else { BufferBindingType::Uniform };
    let module = device.create_shader_module(ShaderModuleDescriptor { label, source: ShaderSource::Wgsl(shader_source(storage).into()) });
    let texture = |binding| BindGroupLayoutEntry {
        binding, visibility: ShaderStages::FRAGMENT, count: None,
        ty: BindingType::Texture { sample_type: TextureSampleType::Float { filterable: false }, view_dimension: TextureViewDimension::D2, multisampled: false },
    };
    let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor { label, entries: &[
        BindGroupLayoutEntry {
            binding: 0, visibility: ShaderStages::FRAGMENT, count: None,
            ty: BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
        },
        texture(1), texture(2), texture(3),
    ] });
    let pl = device.create_pipeline_layout(&PipelineLayoutDescriptor { label, bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
    let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
        label, layout: Some(&pl), primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
        vertex: VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        fragment: Some(FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(),
            targets: &[Some(ColorTargetState { format, blend: None, write_mask: ColorWrites::ALL })],
        }),
        multiview_mask: None, cache: None,
    });
    (pipeline, layout)
}
