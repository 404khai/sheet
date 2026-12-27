//! Color-only backdrop steps and a uniform-buffer frost fallback. A color
//! step before the first blur needs an exact texel read.

use rune::compose::EffectSlot;
use rune::render::EffectSite;
use rune::{ColorMatrix, El, wgpu};
use sheet_css::paint::ColorFilter;

pub(super) const MARK: u32 = 0x5343;

// Each slot carries one function through Rune's retained display list. Only
// the last requests a backdrop and draws. Earlier slots carry data only.
pub(crate) fn apply(e: El, step: ColorFilter, index: usize, last: bool) -> El {
    use ColorFilter::*;
    let (kind, amount) = match step {
        Brightness(v) => (0., v), Contrast(v) => (1., v), Saturate(v) => (2., v), Grayscale(v) => (3., v),
        Sepia(v) => (4., v), Invert(v) => (5., v), Opacity(v) => (6., v), HueRotate(v) => (7., v),
    };
    let e = e.effect(MARK).effect_data([kind, amount, index as f32, 0.]).effect_applies_opacity(true);
    if !last { return e; }
    e.effect_backdrop(true).effect_backdrop_bounded(true).effect_backdrop_coalesce(true)
}

// Seven vec4s of geometry and flags followed by three rows per matrix.
// On devices without storage buffers the array must fit a 16 KiB uniform.
const HEADER: u64 = 7 * 16;
const MATRIX: u64 = 3 * 16;
const UNIFORM_STEPS: usize = ((16 * 1024 - HEADER) / MATRIX) as usize;

pub(super) enum Filter {
    Color(Vec<ColorMatrix>),
    Frost,
}

#[derive(Default)]
pub(super) struct Runs {
    limit: usize,
    pending: Vec<ColorFilter>,
    layers: Vec<(u32, Filter)>,
}

impl Runs {
    pub fn record(&mut self, slot: &EffectSlot<'_>) {
        use ColorFilter::*;
        let [kind, v, index, _] = slot.data;
        if self.pending.len() != index as usize { self.pending.clear(); }
        self.pending.push(match kind as u8 {
            0 => Brightness(v), 1 => Contrast(v), 2 => Saturate(v), 3 => Grayscale(v),
            4 => Sepia(v), 5 => Invert(v), 6 => Opacity(v), _ => HueRotate(v),
        });
        if slot.backdrop {
            let steps = crate::paint::effect::color_steps(&self.pending, self.limit);
            self.layers.push((slot.index, Filter::Color(steps)));
            self.pending.clear();
        }
    }

    pub fn frost(&mut self, index: u32) { self.layers.push((index, Filter::Frost)); }

    pub fn is_empty(&self) -> bool { self.layers.is_empty() }

    pub fn get(&self, index: u32) -> Option<&Filter> {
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

// As with subtree filters, only opacity changes alpha. The last column of
// the three RGB rows holds the constant bias.
fn params(site: &EffectSite<'_>, filter: &Filter) -> Vec<[[u8; 4]; 4]> {
    let (steps, frost) = match filter {
        Filter::Color(matrices) => (matrices.as_slice(), 0.),
        Filter::Frost => (&[][..], FROST.len() as f32),
    };
    let alpha = steps.iter().map(|m| m.to_rows()[3][3]).product();
    let i = site.instance;
    let header = [
        i.rect, i.radii, i.clip, i.fade.map(f32::from_bits),
        [site.origin[0], site.origin[1], site.fade_stops[0], site.fade_stops[1]],
        [site.opacity, u8::from(site.srgb_blend) as f32, site.slant, alpha],
        [steps.len() as f32, frost, 0., 0.],
    ];
    if matches!(filter, Filter::Frost) {
        // A bounded copy only contains the scissor in window coordinates.
        // Sampling past it could pick up a previous layer's pixels.
        let [x, y, w, h] = site.scissor.map(|v| v as f32);
        let [ox, oy] = site.origin.map(f32::floor);
        let bounds = [x + ox, y + oy, x + ox + w - 1., y + oy + h - 1.];
        let sigma = site.data[0] * site.scale;
        let offsets = FROST.iter().map(|row| row.map(|v| v * sigma));
        return header.into_iter().chain([bounds]).chain(offsets).map(|row| row.map(f32::to_ne_bytes)).collect();
    }
    let rows = steps.iter().flat_map(|m| m.to_rows().into_iter().take(3)).map(|[r, g, b, _, bias]| [r, g, b, bias]);
    header.into_iter().chain(rows).map(|row| row.map(f32::to_ne_bytes)).collect()
}

#[derive(Default)]
pub(super) struct Colors {
    pipelines: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    buffers: Vec<wgpu::Buffer>,
    used: usize,
    storage: bool,
}

impl Colors {
    pub fn begin_frame(&mut self, limits: &wgpu::Limits) -> Runs {
        self.used = 0;
        // A runtime-sized array keeps one-step filters small and preserves
        // every intermediate clamp even for long sequences.
        let bytes = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size);
        self.storage = limits.max_storage_buffers_per_shader_stage > 0 && bytes >= HEADER + MATRIX;
        let limit = if self.storage { ((bytes - HEADER) / MATRIX) as usize } else { UNIFORM_STEPS };
        Runs { limit, ..Default::default() }
    }

    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, pass: &mut wgpu::RenderPass<'_>,
        site: &EffectSite<'_>, backdrop: &wgpu::TextureView, filter: &Filter,
    ) {
        let k = self.pipelines.iter().position(|p| p.0 == site.format).unwrap_or_else(|| {
            let (pipeline, layout) = pipeline(device, site.format, self.storage);
            self.pipelines.push((site.format, pipeline, layout));
            self.pipelines.len() - 1
        });
        let (_, pipeline, layout) = &self.pipelines[k];
        let data = params(site, filter);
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
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(backdrop) },
            ],
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn pipeline(device: &wgpu::Device, format: wgpu::TextureFormat, storage: bool) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    use wgpu::*;
    // A headless capture can be the first user of runtime WGSL.
    wgpu::register_wgsl_compiler();
    let label = Some("backdrop color");
    let (ty, space, length) = if storage {
        (BufferBindingType::Storage { read_only: true }, "storage, read", String::new())
    } else {
        (BufferBindingType::Uniform, "uniform", format!(", {}", 3 * UNIFORM_STEPS))
    };
    let source = [rune::render::CLIP_WGSL, include_str!("color.wgsl")].join("\n")
        .replace("PARAM_SPACE", space).replace("ROW_COUNT", &length);
    let module = device.create_shader_module(ShaderModuleDescriptor { label, source: ShaderSource::Wgsl(source.into()) });
    let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor { label, entries: &[
        BindGroupLayoutEntry {
            binding: 0, visibility: ShaderStages::FRAGMENT, count: None,
            ty: BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
        },
        BindGroupLayoutEntry {
            binding: 1, visibility: ShaderStages::FRAGMENT, count: None,
            ty: BindingType::Texture { sample_type: TextureSampleType::Float { filterable: false }, view_dimension: TextureViewDimension::D2, multisampled: false },
        },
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
