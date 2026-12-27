//! Color-only backdrop steps. Rune's blur pyramid has a minimum positive
//! radius, so a filter before the first blur needs an exact texel read.

use rune::render::EffectSite;
use rune::{El, wgpu};
use sheet_css::paint::ColorFilter;

pub(super) const MARK: u32 = 0x5343;

pub(crate) fn apply(e: El, step: ColorFilter) -> El {
    use ColorFilter::*;
    let (kind, amount) = match step {
        Brightness(v) => (0., v), Contrast(v) => (1., v), Saturate(v) => (2., v), Grayscale(v) => (3., v),
        Sepia(v) => (4., v), Invert(v) => (5., v), Opacity(v) => (6., v), HueRotate(v) => (7., v),
    };
    e.effect(MARK).effect_data([kind, amount, 0., 0.]).effect_applies_opacity(true)
        .effect_backdrop(true).effect_backdrop_bounded(true).effect_backdrop_coalesce(true)
}

// As with subtree filters, only opacity changes alpha. The last column of
// the three RGB rows holds the constant bias.
fn uniforms(site: &EffectSite<'_>) -> [[f32; 4]; 9] {
    use ColorFilter::*;
    let [kind, v, ..] = site.data;
    let step = match kind as u8 {
        0 => Brightness(v), 1 => Contrast(v), 2 => Saturate(v), 3 => Grayscale(v),
        4 => Sepia(v), 5 => Invert(v), 6 => Opacity(v), _ => HueRotate(v),
    };
    let matrix = crate::paint::effect::color_matrix(step).to_rows();
    let row = |[r, g, b, _, bias]: [f32; 5]| [r, g, b, bias];
    let i = site.instance;
    [
        i.rect, i.radii, i.clip, i.fade.map(f32::from_bits),
        [site.origin[0], site.origin[1], site.fade_stops[0], site.fade_stops[1]],
        [site.opacity, u8::from(site.srgb_blend) as f32, site.slant, matrix[3][3]],
        row(matrix[0]), row(matrix[1]), row(matrix[2]),
    ]
}

#[derive(Default)]
pub(super) struct Colors {
    pipelines: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    buffers: Vec<wgpu::Buffer>,
}

impl Colors {
    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, pass: &mut wgpu::RenderPass<'_>,
        site: &EffectSite<'_>, backdrop: &wgpu::TextureView, index: usize,
    ) {
        let k = self.pipelines.iter().position(|p| p.0 == site.format).unwrap_or_else(|| {
            let (pipeline, layout) = pipeline(device, site.format);
            self.pipelines.push((site.format, pipeline, layout));
            self.pipelines.len() - 1
        });
        let (_, pipeline, layout) = &self.pipelines[k];
        let data = uniforms(site).map(|row| row.map(f32::to_ne_bytes));
        let bytes = data.as_flattened().as_flattened();
        // Queue writes precede submission. Each draw in a frame needs its own
        // uniform storage, even when the backdrop texture can be reused.
        if self.buffers.len() == index {
            self.buffers.push(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("backdrop color"), size: bytes.len() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
            }));
        }
        let buffer = &self.buffers[index];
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

fn pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    use wgpu::*;
    // A headless capture can be the first user of runtime WGSL.
    wgpu::register_wgsl_compiler();
    let label = Some("backdrop color");
    let source = [rune::render::CLIP_WGSL, include_str!("color.wgsl")].join("\n");
    let module = device.create_shader_module(ShaderModuleDescriptor { label, source: ShaderSource::Wgsl(source.into()) });
    let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor { label, entries: &[
        BindGroupLayoutEntry {
            binding: 0, visibility: ShaderStages::FRAGMENT, count: None,
            ty: BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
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
