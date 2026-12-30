//! A Paper shader as one of Rune's own element shaders, for a window that draws it in its
//! frame instead of reading pixels back: the browser viewer. Both of Paper's stages run in the
//! fragment stage, and the uniforms travel in the 64 floats Rune gives an element.

use std::sync::OnceLock;

use rune::{ElementShader, Pixels, ShaderSpec, ShaderUniforms};

use crate::glsl::Ty;
use crate::picture::Treatment;
use crate::{Params, STILL_SECONDS, Shader, Uniform};

/// Floats before the shader's own: how fast time runs, and where it starts.
#[cfg(not(target_arch = "wasm32"))]
const CLOCK_FLOATS: usize = 2;

/// Uniforms Rune knows better than the design: they follow the pixels being drawn.
fn from_frame(name: &str) -> bool {
    matches!(name, "u_time" | "u_resolution" | "u_pixelRatio")
}

/// The uniforms `shader` is handed, in the order they are packed.
fn members(shader: &Shader) -> Vec<(String, Ty)> {
    crate::glsl::uniforms(crate::vertex_source(), &shader.fragment).into_iter().filter(|(name, _)| !from_frame(name)).collect()
}

/// A colour in two floats, each holding two bytes exactly.
fn packed_color(c: [f32; 4]) -> [f32; 2] {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round();
    [byte(c[0]) * 256.0 + byte(c[1]), byte(c[2]) * 256.0 + byte(c[3])]
}

/// The picture a shader samples, made from the one its params name; `None` draws without one.
pub fn picture(shader: &Shader, source: Option<&Pixels>) -> Option<Pixels> {
    let (w, h, rgba) = source.or_else(|| shader.placeholder())?.to_rgba()?;
    let image = image::RgbaImage::from_raw(w, h, rgba).filter(|_| w > 0 && h > 0)?;
    let made = Treatment::of(&shader.name).apply(image);
    Some(Pixels::from_rgba(made.width(), made.height(), made.into_raw()))
}

fn noise() -> &'static Pixels {
    static NOISE: OnceLock<Pixels> = OnceLock::new();
    NOISE.get_or_init(|| {
        let image = image::load_from_memory(include_bytes!("../data/noise.png")).map(|i| i.to_rgba8()).unwrap_or_else(|_| image::RgbaImage::new(1, 1));
        Pixels::from_rgba(image.width(), image.height(), image.into_raw())
    })
}

/// `shader` with `params` as an element shader. `source` is what [`wgsl`] wrote for it and
/// `picture` what [`picture`] made.
pub fn element(shader: &Shader, params: &Params, source: &ShaderSpec, picture: Option<&Pixels>, animate: bool) -> ElementShader {
    let mut values = shader.uniforms(params);
    let aspect = |p: &Pixels| {
        let (w, h) = p.size();
        w as f32 / h.max(1) as f32
    };
    values.insert("u_noiseTextureAspectRatio".into(), Uniform::Float(aspect(noise())));
    values.insert("u_isImage".into(), Uniform::Float(f32::from(u8::from(picture.is_some()))));
    values.insert("u_imageAspectRatio".into(), Uniform::Float(picture.map_or(1.0, aspect)));
    let speed = if animate && shader.animates(params) { params.number("speed") as f32 } else { 0.0 };
    let mut uniforms = ShaderUniforms::new().vec2([speed, params.time(STILL_SECONDS)]);
    for (name, ty) in members(shader) {
        uniforms = match (ty, values.get(&name)) {
            (Ty::Float | Ty::Bool, Some(Uniform::Float(v))) => uniforms.f32(*v),
            (Ty::Float | Ty::Bool, _) => uniforms.f32(0.0),
            (Ty::Vec2, Some(Uniform::Vec2(v))) => uniforms.vec2(*v),
            (Ty::Vec2, _) => uniforms.vec2([0.0; 2]),
            (Ty::Vec4, Some(Uniform::Vec4(c))) => uniforms.vec2(packed_color(*c)),
            (Ty::Vec4, _) => uniforms.vec2([0.0; 2]),
            (Ty::Vec4Array(n), value) => {
                let colors = match value {
                    Some(Uniform::Vec4s(list)) => list.as_slice(),
                    _ => &[],
                };
                (0..n).fold(uniforms, |u, i| u.vec2(colors.get(i).map_or([0.0; 2], |c| packed_color(*c))))
            }
        };
    }
    let linked;
    let source = if let Some(program) = &params.custom {
        let mut load = String::from("main_1();\n    var sheet_inputs: array<vec4f, 8>;\n");
        for (i, value) in program.values(params).into_iter().enumerate() {
            let at = uniforms.len();
            let slot = |n: usize| format!("sheet_p[{}][{}]", n / 4, n % 4);
            let expression = if program.params[i].kind == crate::ParamKind::Color {
                uniforms = uniforms.vec2(packed_color(value));
                format!("sheet_color({}, {})", slot(at), slot(at + 1))
            } else {
                uniforms = uniforms.f32(value[0]);
                format!("vec4f({}, 0., 0., 0.)", slot(at))
            };
            load.push_str(&format!("    sheet_inputs[{i}] = {expression};\n"));
        }
        load.push_str("    fragColor = sheet_finish(fragColor, sheet_at, u_time, u_resolution, sheet_inputs);");
        let mut wgsl = source.source().replace("main_1();", &load);
        wgsl.push_str(&program.library);
        linked = ShaderSpec::new(wgsl);
        &linked
    } else { source };
    let mut out = ElementShader::new(source).uniforms(uniforms).clock(speed != 0.0);
    let blank = OnceLock::new();
    for sampler in crate::glsl::samplers(&shader.fragment) {
        let pixels = if sampler == "u_noiseTexture" { noise() } else {
            picture.unwrap_or_else(|| blank.get_or_init(|| Pixels::from_rgba(1, 1, vec![0; 4])))
        };
        out = out.texture(pixels);
    }
    out
}

/// The WGSL Rune appends to its element-shader prelude to draw `shader`.
#[cfg(not(target_arch = "wasm32"))]
pub fn wgsl(shader: &Shader) -> Result<String, String> {
    use std::fmt::Write;

    let samplers = crate::glsl::samplers(&shader.fragment);
    let mut head = String::from("#version 450\nvec4 sheet_p[16];\nvec2 sheet_at;\nvec2 u_resolution;\nfloat u_pixelRatio;\nfloat u_time;\n");
    let mut load = String::from("void sheet_load() {\n");
    let mut at = CLOCK_FLOATS;
    let mut next = || {
        let slot = format!("sheet_p[{}].{}", at / 4, ["x", "y", "z", "w"][at % 4]);
        at += 1;
        slot
    };
    for (name, ty) in members(shader) {
        let _ = match ty {
            Ty::Float => writeln!(head, "float {name};").and(writeln!(load, "{name} = {};", next())),
            Ty::Bool => writeln!(head, "float {name}_f;\n#define {name} ({name}_f > 0.5)").and(writeln!(load, "{name}_f = {};", next())),
            Ty::Vec2 => writeln!(head, "vec2 {name};").and(writeln!(load, "{name} = vec2({}, {});", next(), next())),
            Ty::Vec4 => writeln!(head, "vec4 {name};").and(writeln!(load, "{name} = sheet_color({}, {});", next(), next())),
            Ty::Vec4Array(n) => {
                let _ = writeln!(head, "vec4 {name}[{n}];");
                (0..n).try_for_each(|i| writeln!(load, "{name}[{i}] = sheet_color({}, {});", next(), next()))
            }
        };
    }
    load.push_str("}\n");
    if at > rune::MAX_SHADER_UNIFORM_FLOATS {
        return Err(format!("{} takes {at} floats, over the {} an element shader has", shader.name, rune::MAX_SHADER_UNIFORM_FLOATS));
    }
    head.push_str("vec4 sheet_color(float rg, float ba) { return vec4(floor(rg / 256.), mod(rg, 256.), floor(ba / 256.), mod(ba, 256.)) / 255.; }\n");
    head.push_str("vec2 sheet_frag_coord() { return vec2(sheet_at.x, 1. - sheet_at.y) * u_resolution; }\n");
    for s in &samplers {
        let _ = writeln!(head, "vec4 sheet_sample_{s}(vec2 uv) {{ return vec4(uv, 0., 1.); }}\nvec4 sheet_lod_{s}(vec2 uv, float lod) {{ return sheet_sample_{s}(uv); }}\nvec4 sheet_grad_{s}(vec2 uv, vec2 dx, vec2 dy) {{ return sheet_sample_{s}(uv); }}\nvec2 sheet_extent_{s}() {{ return vec2(1.); }}\nivec2 sheet_size_{s}(int lod) {{ return ivec2(sheet_extent_{s}()); }}");
    }
    let stages = crate::glsl::stages(crate::vertex_source(), &shader.fragment, &samplers).map_err(|e| e.to_string())?;
    let glsl = format!("{head}{load}{stages}void main() {{ sheet_load(); sheet_vertex(); sheet_fragment(); }}\n");
    let out = crate::gpu::to_wgsl(&glsl, naga::ShaderStage::Fragment)?;

    // naga's own entry point goes: Rune calls `fs_main` with its inputs.
    let entry = out.find("@fragment").ok_or("naga wrote no entry point")?;
    let mut out = out[..entry].to_owned();
    if let Some(start) = out.find("struct FragmentOutput")
        && let Some(end) = out[start..].find("}\n")
    {
        out.replace_range(start..start + end + 2, "");
    }
    for (slot, s) in samplers.iter().enumerate() {
        body(&mut out, &format!("sheet_sample_{s}"), &format!("(uv: vec2<f32>) -> vec4<f32> {{\n    return rune_tex{slot}_srgb(clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)));\n}}\n"))?;
        body(&mut out, &format!("sheet_extent_{s}"), &format!("() -> vec2<f32> {{\n    return rune_tex{slot}_size();\n}}\n"))?;
        if s == "u_image" && shader.fragment.contains("textureGrad(") {
            body(&mut out, "sheet_grad_u_image", &format!("(uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {{
    let slot = u_rune.tex[{slot}];
    let rect = slot.atlas_uv;
    let place = slot.place_rect;
    if (any(rect.zw <= vec2<f32>(0.0)) || any(place.zw <= vec2<f32>(0.0))) {{ return vec4<f32>(0.0); }}
    let local = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)) * u_rune.pixel_size - place.xy;
    if (any(local < vec2<f32>(0.0)) || any(local > place.zw)) {{ return vec4<f32>(0.0); }}
    let atlas = vec2<f32>(textureDimensions(t_tex{slot}, 0));
    let scale = rect.zw / place.zw;
    let pos = rect.xy + clamp(local * scale, vec2<f32>(0.5), rect.zw - vec2<f32>(0.5));
    let grad = u_rune.pixel_size * scale / atlas;
    let sample = textureSampleGrad(t_tex{slot}, s_src, pos / atlas, dx * grad, dy * grad);
    return rune_to_srgb(rune_tex_convert(sample, (slot.flags & 1u) != 0u, false));
}}\n"))?;
        }
    }
    // Paper takes derivatives inside branches, which GLSL allows and a browser refuses by default.
    out = out.replace("\nfn ", "\n@diagnostic(off, derivative_uniformity)\nfn ");
    // Light a glow adds covers as much as it shines: Rune's layers can't hold it otherwise.
    out.push_str("@diagnostic(off, derivative_uniformity)\n@fragment\nfn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    sheet_p = u_rune.params;
    sheet_at = in.uv;
    u_resolution = u_rune.pixel_size;
    u_pixelRatio = u_rune.scale;
    u_time = u_rune.time * u_rune.params[0].x + u_rune.params[0].y;
    main_1();
    let c = clamp(fragColor, vec4<f32>(0.0), vec4<f32>(1.0));
    let a = max(c.a, max(c.r, max(c.g, c.b)));
    if (a <= 0.0) { return vec4<f32>(0.0); }
    return rune_from_srgb(vec4<f32>(c.rgb / a, a));
}\n");
    Ok(out)
}

/// Writes `with` over the arguments and body of function `name`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn body(out: &mut String, name: &str, with: &str) -> Result<(), String> {
    let missing = || format!("naga dropped {name}");
    let start = out.find(&format!("fn {name}(")).ok_or_else(missing)? + 3 + name.len();
    let end = start + out[start..].find("\n}\n").ok_or_else(missing)? + 3;
    out.replace_range(start..end, with);
    Ok(())
}
