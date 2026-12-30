//! One frame of a shader drawn on the GPU and read back as straight-alpha RGBA, the way Paper's
//! `ShaderMount` draws it into a canvas: `u_time` is seconds × speed, `u_resolution` the
//! canvas in device pixels, `u_pixelRatio` the scale it renders at.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::Pixels;
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen};
use rune::wgpu;
use rune_staging::Readback;

use crate::glsl::{self, Block};
use crate::picture::{self, Treatment};
use crate::{Params, Shader, Uniform};

/// Follow Rune's window policy before creating an offscreen adapter. On Intel-only
/// Macs, even probing Metal's `counterSets` inside `Gpu::try_new` can crash (#66, #67).
pub fn cpu_only() -> bool {
    #[cfg(target_os = "macos")]
    return rune_host::window::macos::skip_prewarm(rune::CpuFirst::Auto);
    #[cfg(not(target_os = "macos"))]
    false
}

/// The GPU to draw with off screen. An error when no adapter is safe to use.
///
/// WARP is the software GPU Windows offers when no real one works. Windows 10's loses its device on
/// text, clipped layers and some shaders, and can crash the process inside `d3d10warp.dll`.
pub fn offscreen_gpu() -> Result<Gpu, String> {
    if cpu_only() { return Err("Sheet is using CPU rendering on this Mac".into()); }
    // The live player retries a failed start, so don't make a WARP device only to refuse it again.
    static REFUSED: AtomicBool = AtomicBool::new(false);
    const WHY: &str = "Windows 10's software GPU can't draw reliably";
    if REFUSED.load(Ordering::Relaxed) { return Err(WHY.into()); }
    let gpu = Gpu::try_new(Gpu::instance(), None)?;
    // wgpu has kept the version in either field, depending on its release.
    let info = gpu.adapter.get_info();
    if is_warp(&gpu) && [&info.driver_info, &info.driver].into_iter().any(|version| is_windows_10_build(version)) {
        REFUSED.store(true, Ordering::Relaxed);
        return Err(WHY.into());
    }
    Ok(gpu)
}

/// Whether `gpu` is WARP, of any Windows version.
pub fn is_warp(gpu: &Gpu) -> bool {
    let info = gpu.adapter.get_info();
    info.backend == wgpu::Backend::Dx12 && info.device_type == wgpu::DeviceType::Cpu
}

/// Whether a system file's version, such as `10.0.19041.5965`, is from before Windows 11.
pub(crate) fn is_windows_10_build(version: &str) -> bool {
    version.split('.').nth(2).and_then(|build| build.parse::<u32>().ok()).is_some_and(|build| build < 22_000)
}

/// Paper's default cap on a shader canvas: 1920×1080 at 2×.
pub const MAX_PIXELS: f32 = 1920.0 * 1080.0 * 4.0;
const RETAIN_PIXELS: u32 = 2_500_000;
pub(crate) const MAX_BATCH: usize = 8;
const NOISE: &str = "u_noiseTexture";
/// Pictures kept on the GPU between frames.
const MAX_PICTURES: usize = 24;

#[derive(Debug)]
pub enum RenderError {
    /// The GLSL could not be rewritten or compiled; the box stays empty.
    Compile { shader: String, detail: String },
    Readback,
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenderError::Compile { shader, detail } => write!(f, "the {shader} shader could not be compiled ({detail}); its box draws empty, and the design is unchanged"),
            RenderError::Readback => write!(f, "the GPU did not return a shader frame; retry the preview"),
        }
    }
}

impl std::error::Error for RenderError {}

struct CachedProgram {
    definition: Cow<'static, Shader>,
    result: Result<Program, String>,
}

// The registry is immutable. A caller can also supply a mutable definition
// with the same name, so only borrow a verified registry entry.
fn definition(shader: &Shader) -> Cow<'static, Shader> {
    match crate::get(&shader.name) {
        Some(builtin) if std::ptr::eq(builtin, shader) => Cow::Borrowed(builtin),
        _ => Cow::Owned(shader.clone()),
    }
}

struct Program {
    pipeline: wgpu::RenderPipeline,
    block: Block,
    buffer: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    samplers: Vec<String>,
    /// The picture bound, and the textures and uniforms bound with it.
    bind: Option<(Option<PictureKey>, wgpu::BindGroup)>,
    time: Option<u64>,
    noise_aspect: f32,
    inputs: Option<Inputs>,
}

/// A picture as one shader samples it: which pixels, what is made of them, with mipmaps or not.
type PictureKey = ((u64, u64), Treatment, bool);

struct Texture {
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    aspect: f32,
}

struct Inputs {
    picture: Option<PictureKey>,
    params: Params,
    size: (u32, u32),
    scale: f32,
}

pub struct Renderer {
    #[cfg(test)]
    pub(super) lifetime: std::sync::Arc<()>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    programs: HashMap<(String, Option<std::sync::Arc<str>>), CachedProgram>,
    target: Option<Target>,
    noise: Option<Texture>,
    /// The last used at the end.
    pictures: Vec<(Option<PictureKey>, Texture)>,
    #[cfg(test)]
    pub(super) submissions: usize,
}

struct Target {
    surface: Offscreen,
    slots: Vec<Readback>,
}

impl Target {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sheet shader target"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Self { surface: Offscreen::from_texture(texture), slots: Vec::new() }
    }
}

#[derive(Clone, Copy)]
pub struct Draw<'a> {
    shader: &'a Shader,
    params: &'a Params,
    pixels: (u32, u32),
    scale: f32,
    seconds: f32,
    picture: Option<&'a Pixels>,
}

impl<'a> Draw<'a> {
    pub fn new(shader: &'a Shader, params: &'a Params, size: (f32, f32), scale: f32, seconds: f32) -> Self {
        let mut scale = if scale.is_finite() && scale > 0.0 { scale } else { 0.25 };
        let (w, h) = (size.0.max(1.0), size.1.max(1.0));
        if w * h * scale * scale > MAX_PIXELS {
            scale = (MAX_PIXELS / (w * h)).sqrt();
        }
        let pixels = (((w * scale).round() as u32).clamp(1, 8192), ((h * scale).round() as u32).clamp(1, 8192));
        Self { shader, params, pixels, scale, seconds, picture: None }
    }

    /// The picture the params name once it has loaded. A shader named none draws its placeholder.
    pub fn with_picture(mut self, picture: Option<&'a Pixels>) -> Self {
        self.picture = picture;
        self
    }

    fn picture(&self) -> Option<&'a Pixels> {
        match self.params.image() {
            Some(_) => self.picture,
            None => self.shader.placeholder(),
        }
    }

    fn batch_len(draws: &[Self]) -> usize {
        let (w, h) = draws[0].pixels;
        let pitch = rune_staging::padded_row_bytes(w, 4);
        let limit = (RETAIN_PIXELS * 4 / pitch / h).clamp(1, MAX_BATCH as u32) as usize;
        let mut n = 1;
        while n < limit && n < draws.len()
            && draws[n].pixels == (w, h)
            && !draws[..n].iter().any(|d| d.shader.name == draws[n].shader.name)
        {
            n += 1;
        }
        n
    }
}

/// A frame's pixels: straight-alpha sRGB RGBA, row by row.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Renderer {
    pub fn new(gpu: &Gpu) -> Renderer {
        // Offscreen page captures can compile Paper shaders before a Rune window exists.
        wgpu::register_wgsl_compiler();
        Renderer {
            #[cfg(test)]
            lifetime: Default::default(),
            #[cfg(test)]
            submissions: 0,
            device: gpu.device.clone(), queue: gpu.queue.clone(), programs: HashMap::new(), target: None, noise: None, pictures: Vec::new(),
        }
    }

    fn upload(&self, label: &str, levels: &[image::RgbaImage]) -> Texture {
        let (w, h) = levels.first().map_or((1, 1), |l| l.dimensions());
        let extent = |w, h| wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: extent(w, h),
            mip_level_count: levels.len().max(1) as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (level, pixels) in levels.iter().enumerate() {
            let (w, h) = pixels.dimensions();
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                pixels.as_raw(),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: Some(h) },
                extent(w, h),
            );
        }
        // As Paper sets it: clamped at the edges, linear every way.
        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some(label),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        Texture { view: texture.create_view(&Default::default()), sampler, aspect: w as f32 / h.max(1) as f32 }
    }

    /// Readies the picture a shader samples and moves it to the end of the list; a clear px
    /// stands in for none.
    fn ready_picture(&mut self, picture: Option<&Pixels>, key: Option<PictureKey>) {
        if let Some(i) = self.pictures.iter().position(|(k, _)| *k == key) {
            let kept = self.pictures.remove(i);
            return self.pictures.push(kept);
        }
        let image = picture.zip(key)
            .and_then(|(p, (_, treatment, _))| {
                let (w, h, rgba) = p.to_rgba()?;
                Some(treatment.apply(image::RgbaImage::from_raw(w, h, rgba).filter(|i| w > 0 && h > 0 && i.len() >= 4)?))
            })
            .unwrap_or_else(|| image::RgbaImage::new(1, 1));
        let levels = if key.is_some_and(|(.., mipmaps)| mipmaps) { picture::mips(image) } else { vec![image] };
        let texture = self.upload("paper picture", &levels);
        if self.pictures.len() >= MAX_PICTURES {
            self.pictures.remove(0);
        }
        self.pictures.push((key, texture));
    }

    fn compile(&mut self, shader: &Shader, custom: Option<&crate::custom::Custom>) -> Result<Program, String> {
        let (r, fs_src) = fragment(shader, custom)?;
        if self.noise.is_none() && r.samplers.iter().any(|s| s == NOISE) {
            let img = image::load_from_memory(include_bytes!("../data/noise.png")).map(|i| i.to_rgba8()).unwrap_or_else(|_| image::RgbaImage::new(1, 1));
            self.noise = Some(self.upload("paper noise", &[img]));
        }
        let noise_aspect = self.noise.as_ref().map_or(1.0, |n| n.aspect);
        let device = &self.device;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let vs_src = to_wgsl(&r.vertex, naga::ShaderStage::Vertex).map_err(|e| format!("vertex: {e}"))?;
        let stage = |src: String, label: &str| device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let vs = stage(vs_src, "paper vertex");
        let fs = stage(fs_src, &shader.name);
        let mut entries = vec![wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        }];
        for binding in (1..).step_by(2).take(r.samplers.len()) {
            entries.push(wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            });
            entries.push(wgpu::BindGroupLayoutEntry { binding: binding + 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None });
        }
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("paper uniforms"), entries: &entries });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("paper"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(&shader.name),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &vs, entry_point: Some("main"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &fs,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: OFFSCREEN_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        if let Some(e) = pollster_block(scope.pop()) {
            return Err(e.to_string());
        }
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("paper uniforms"),
            size: r.block.size as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Match exactly the declarations that glsl::pack accepts for a scalar.
        let time = r.block.member("u_time")
            .filter(|m| matches!(m.ty, glsl::Ty::Float | glsl::Ty::Bool))
            .map(|m| m.offset as u64);
        Ok(Program { pipeline, block: r.block, buffer, layout, samplers: r.samplers, bind: None, time, noise_aspect, inputs: None })
    }

    /// Draws `shader` with `params` into a box of `size` CSS px at `scale` device pixels per px
    /// (lowered to stay within [`MAX_PIXELS`]), `seconds` into its animation. A picture its
    /// params name is left out; [`Draw::with_picture`] takes it.
    pub fn render(&mut self, shader: &Shader, params: &Params, size: (f32, f32), scale: f32, seconds: f32) -> Result<Frame, RenderError> {
        self.submit(&[Draw::new(shader, params, size, scale, seconds)]).next().ok_or(RenderError::Readback)?
    }

    pub fn render_batch(&mut self, mut draws: &[Draw<'_>]) -> Vec<Result<Frame, RenderError>> {
        let mut frames = Vec::with_capacity(draws.len());
        while !draws.is_empty() {
            let batch = self.submit(draws);
            draws = &draws[batch.len()..];
            frames.extend(batch);
        }
        frames
    }

    pub(crate) fn submit(&mut self, draws: &[Draw<'_>]) -> impl ExactSizeIterator<Item = Result<Frame, RenderError>> {
        let draws = &draws[..Draw::batch_len(draws)];
        let (width, height) = draws[0].pixels;
        let mut target = self.target.take().filter(|t| (t.surface.width, t.surface.height) == (width, height))
            .unwrap_or_else(|| Target::new(&self.device, width, height));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut frames = [const { Err(RenderError::Readback) }; MAX_BATCH];
        for (i, &draw) in draws.iter().enumerate() {
            frames[i] = self.encode(draw, &target.surface, &mut encoder).map(|()| {
                while target.slots.len() <= i {
                    target.slots.push(Readback::new(&self.device, "sheet shader readback", width, height, 4));
                }
                target.slots[i].copy_from(&mut encoder, target.surface.texture());
                Frame { width, height, rgba: Vec::new() }
            });
        }
        let mut reusable = true;
        if frames.iter().any(Result::is_ok) {
            self.queue.submit([encoder.finish()]);
            #[cfg(test)]
            { self.submissions += 1; }
            for (i, result) in frames.iter().enumerate() {
                if result.is_ok() {
                    target.slots[i].buffer().slice(..).map_async(wgpu::MapMode::Read, |_| {});
                }
            }
            reusable = wgpu::health::poll(&self.device, wgpu::PollType::wait_indefinitely()).is_ok();
        }
        for (i, result) in frames.iter_mut().enumerate() {
            let Ok(frame) = result else { continue };
            if let Some(mut rgba) = target.slots[i].try_take_mapped() {
                unpremultiply(&mut rgba);
                frame.rgba = rgba;
            } else {
                reusable = false;
                *result = Err(RenderError::Readback);
            }
        }
        if reusable && width * height <= RETAIN_PIXELS {
            self.target = Some(target);
        }
        frames.into_iter().take(draws.len())
    }

    fn encode(&mut self, draw: Draw<'_>, target: &Offscreen, encoder: &mut wgpu::CommandEncoder) -> Result<(), RenderError> {
        let Draw { shader, params, pixels: (pw, ph), scale, seconds, .. } = draw;
        let picture = draw.picture();
        let key = picture.map(|p| (p.signature(), Treatment::of(&shader.name), shader.mipmaps));
        if shader.takes_image() {
            self.ready_picture(picture, key);
        }
        let key_program = (shader.name.clone(), params.custom.as_ref().map(|p| p.source.clone()));
        // Code revisions must not displace another node using the same preset,
        // or accumulate indefinitely while the editor is open.
        if self.programs.len() >= crate::all().len() + 32 && !self.programs.contains_key(&key_program) {
            self.programs.retain(|(_, source), _| source.is_none());
        }
        let program = match self.programs.get_mut(&key_program) {
            Some(p) if std::ptr::eq(p.definition.as_ref(), shader) => &mut p.result,
            Some(p) if p.definition.fragment == shader.fragment && p.definition.mipmaps == shader.mipmaps => {
                // A different parameter table or set of constants can reuse the
                // pipeline, but the next draw must pack its own uniform block.
                if p.definition.params != shader.params || p.definition.constants != shader.constants {
                    p.definition = definition(shader);
                    if let Ok(program) = &mut p.result {
                        program.inputs = None;
                    }
                }
                &mut p.result
            }
            _ => {
                let entry = CachedProgram { definition: definition(shader), result: self.compile(shader, params.custom.as_deref()) };
                &mut self.programs.entry(key_program).insert_entry(entry).into_mut().result
            }
        };
        let program = program.as_mut().map_err(|e| RenderError::Compile { shader: shader.name.clone(), detail: e.clone() })?;
        let time = params.time(seconds);
        let bound = self.pictures.last().map(|(_, t)| t).filter(|_| shader.takes_image());
        let bind = match &mut program.bind {
            Some((k, bind)) if *k == key => &*bind,
            stale => {
                let mut entries = vec![wgpu::BindGroupEntry { binding: 0, resource: program.buffer.as_entire_binding() }];
                for (i, name) in program.samplers.iter().enumerate() {
                    let Some(t) = (if name == NOISE { self.noise.as_ref() } else { bound }) else { continue };
                    let binding = 1 + 2 * i as u32;
                    entries.push(wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(&t.view) });
                    entries.push(wgpu::BindGroupEntry { binding: binding + 1, resource: wgpu::BindingResource::Sampler(&t.sampler) });
                }
                let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("paper"), layout: &program.layout, entries: &entries });
                &stale.insert((key, bind)).1
            }
        };
        // Readback finishes each submission before the next render. A program
        // can keep its bindings and most animation frames only update u_time.
        if program.inputs.as_ref().is_some_and(|i| i.size == (pw, ph) && i.scale == scale && i.picture == key && &i.params == params) {
            if let Some(offset) = program.time {
                self.queue.write_buffer(&program.buffer, offset, &time.to_le_bytes());
            }
        } else {
            let mut values = shader.uniforms(params);
            values.insert("u_time".into(), Uniform::Float(time));
            values.insert("u_resolution".into(), Uniform::Vec2([pw as f32, ph as f32]));
            values.insert("u_pixelRatio".into(), Uniform::Float(scale));
            values.insert("u_noiseTextureAspectRatio".into(), Uniform::Float(program.noise_aspect));
            values.insert("u_isImage".into(), Uniform::Float(f32::from(u8::from(key.is_some()))));
            values.insert("u_imageAspectRatio".into(), Uniform::Float(bound.map_or(1.0, |t| t.aspect)));
            if let Some(custom) = &params.custom {
                values.insert("sheet_inputs".into(), Uniform::Vec4s(custom.values(params)));
            }
            let bytes = glsl::pack(&program.block, &values);
            self.queue.write_buffer(&program.buffer, 0, &bytes);
            program.inputs = Some(Inputs { picture: key, params: params.clone(), size: (pw, ph), scale });
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("paper shader"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&program.pipeline);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..6, 0..1);
        }
        Ok(())
    }
}

/// Pass the preset pixel and the same uniforms as the Rune element path
/// through a typed adapter. Authored code never enters the GLSL rewriter.
pub(crate) fn fragment(shader: &Shader, custom: Option<&crate::custom::Custom>) -> Result<(glsl::Rewritten, String), String> {
    let source = custom.map(|_| {
        let mut src = shader.fragment.replace("void main()", "void sheet_original()");
        src.push_str("
uniform vec4 sheet_inputs[8];
vec4 sheet_adjust(vec4 c, vec2 uv, float t, vec2 res, vec4 args[8]) { return c; }
void main() {
    sheet_original();
    fragColor = sheet_adjust(fragColor, gl_FragCoord.xy / u_resolution, u_time, u_resolution, sheet_inputs);
}
");
        src
    });
    let r = glsl::rewrite(crate::vertex_source(), source.as_ref().unwrap_or(&shader.fragment), shader.mipmaps).map_err(|e| e.to_string())?;
    let mut fs = to_wgsl(&r.fragment, naga::ShaderStage::Fragment)?;
    if let Some(program) = custom {
        crate::element::body(&mut fs, "sheet_adjust",
            "(c: vec4f, uv: vec2f, t: f32, res: vec2f, args: array<vec4f, 8>) -> vec4f { return sheet_finish(c, vec2f(uv.x, 1.0 - uv.y), t, res, args); }\n")?;
        fs.push_str(&program.library);
        let linked = naga::front::wgsl::parse_str(&fs).map_err(|e| e.emit_to_string(&fs))?;
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&linked)
            .map_err(|e| e.emit_to_string(&fs))?;
    }
    Ok((r, fs))
}

/// GLSL 4.50 → WGSL through naga, since Rune's Metal backend takes WGSL alone.
pub fn to_wgsl(glsl: &str, stage: naga::ShaderStage) -> Result<String, String> {
    let module = naga::front::glsl::Frontend::default()
        .parse(&naga::front::glsl::Options::from(stage), glsl)
        .map_err(|e| e.emit_to_string(glsl))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|e| e.emit_to_string(glsl))?;
    naga::back::wgsl::write_string(&module, &info, naga::back::wgsl::WriterFlags::empty()).map_err(|e| e.to_string())
}

/// Paper draws into a premultiplied canvas; Rune's pixels are straight alpha. A glow adds light
/// without covering anything, which straight alpha can't say, so it covers as much as it shines.
pub(crate) fn unpremultiply(rgba: &mut [u8]) {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let rgba = sheet_appkit::straight_rgba_blocks::<true>(rgba);
    for p in rgba.as_chunks_mut::<4>().0 {
        p[3] = p[3].max(p[0]).max(p[1]).max(p[2]);
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

/// Waits on a future that wgpu resolves synchronously on native backends.
fn pollster_block<F: std::future::Future>(f: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    let mut f = std::pin::pin!(f);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}
