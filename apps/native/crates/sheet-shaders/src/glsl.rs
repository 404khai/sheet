//! Paper's GLSL ES 3.00 sources rewritten into the GLSL 4.50 naga reads: loose uniforms
//! gathered into one std140 block (shared by both stages so offsets agree), varyings given
//! locations, each sampler split into a texture and a sampler, and the quad's corners taken
//! from the vertex index instead of a vertex buffer.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Float,
    /// A `bool` uniform, held as a float (1 or 0) because blocks cannot hold bools here.
    Bool,
    Vec2,
    Vec4,
    Vec4Array(usize),
}

impl Ty {
    fn parse(ty: &str, count: Option<usize>) -> Option<Ty> {
        Some(match (ty, count) {
            ("float", None) => Ty::Float,
            ("bool", None) => Ty::Bool,
            ("vec2", None) => Ty::Vec2,
            ("vec4", None) => Ty::Vec4,
            ("vec4", Some(n)) => Ty::Vec4Array(n),
            _ => return None,
        })
    }

    /// std140 (alignment, size).
    fn layout(self) -> (usize, usize) {
        match self {
            Ty::Float | Ty::Bool => (4, 4),
            Ty::Vec2 => (8, 8),
            Ty::Vec4 => (16, 16),
            Ty::Vec4Array(n) => (16, 16 * n),
        }
    }

    fn decl(self, name: &str) -> String {
        match self {
            Ty::Float => format!("float {name};"),
            Ty::Bool => format!("float {name}_f;"),
            Ty::Vec2 => format!("vec2 {name};"),
            Ty::Vec4 => format!("vec4 {name};"),
            Ty::Vec4Array(n) => format!("vec4 {name}[{n}];"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub name: String,
    pub ty: Ty,
    pub offset: usize,
}

/// The uniform block both stages declare.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub members: Vec<Member>,
    /// Bytes, a multiple of 16.
    pub size: usize,
}

impl Block {
    pub fn member(&self, name: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.name == name)
    }

    fn push(&mut self, name: &str, ty: Ty) {
        if self.member(name).is_some() {
            return;
        }
        let (align, size) = ty.layout();
        let offset = self.size.div_ceil(align) * align;
        self.members.push(Member { name: name.to_owned(), ty, offset });
        self.size = offset + size;
    }

    fn finish(&mut self) {
        self.size = self.size.div_ceil(16).max(1) * 16;
    }

    fn glsl(&self) -> String {
        let mut s = String::from("layout(std140, set = 0, binding = 0) uniform SheetUniforms {\n");
        for m in &self.members {
            s.push_str("  ");
            s.push_str(&m.ty.decl(&m.name));
            s.push('\n');
        }
        s.push_str("};\n");
        for m in self.members.iter().filter(|m| m.ty == Ty::Bool) {
            s.push_str(&format!("#define {0} ({0}_f > 0.5)\n", m.name));
        }
        s
    }
}

/// `uniform [precision] type name[N];` → (type, name, N).
fn uniform_decl(line: &str) -> Option<(String, String, Option<usize>)> {
    let rest = line.trim().strip_prefix("uniform ")?.trim_end_matches(';').trim();
    let words: Vec<&str> = rest.split_whitespace().filter(|w| !matches!(*w, "lowp" | "mediump" | "highp")).collect();
    let [ty, name] = words.as_slice() else { return None };
    match name.split_once('[') {
        Some((n, count)) => Some((ty.to_string(), n.to_owned(), count.trim_end_matches(']').parse().ok())),
        None => Some((ty.to_string(), name.to_string(), None)),
    }
}

/// `in|out [precision] vec2 v_name;` → `vec2 v_name;`.
fn varying<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let decl = line.strip_prefix(keyword)?.strip_prefix(' ')?;
    let decl = ["lowp ", "mediump ", "highp "].iter().find_map(|p| decl.strip_prefix(p)).unwrap_or(decl);
    let mut words = decl.split_whitespace();
    words.next()?;
    (words.next()?.starts_with("v_") && words.next().is_none()).then_some(decl)
}

#[derive(Debug)]
pub struct Rewritten {
    pub vertex: String,
    pub fragment: String,
    pub block: Block,
    /// The samplers the fragment stage reads, in binding order: the first one's texture is
    /// binding 1 and its sampler 2, the next one's 3 and 4.
    pub samplers: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RewriteError {
    UnknownUniform { line: String },
}

impl std::fmt::Display for RewriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RewriteError::UnknownUniform { line } => write!(f, "a shader declares a uniform of a type Sheet cannot pass: `{line}`"),
        }
    }
}

struct Split {
    body: Vec<String>,
    uniforms: Vec<(String, Ty)>,
    samplers: Vec<String>,
}

fn split(src: &str) -> Result<Split, RewriteError> {
    let mut out = Split { body: Vec::new(), uniforms: Vec::new(), samplers: Vec::new() };
    for line in src.lines() {
        let t = line.trim();
        if t.starts_with("#version") || t.starts_with("precision ") {
            continue;
        }
        if let Some((ty, name, count)) = uniform_decl(t) {
            if ty == "sampler2D" {
                out.samplers.push(name);
            } else {
                let ty = Ty::parse(&ty, count).ok_or_else(|| RewriteError::UnknownUniform { line: t.to_owned() })?;
                out.uniforms.push((name, ty));
            }
            continue;
        }
        out.body.push(line.to_owned());
    }
    Ok(out)
}

/// naga takes no combined samplers as arguments. The only one Paper's helpers are handed is
/// the picture, so they read that and lose the argument.
fn without_sampler_arguments(body: &mut [String]) {
    const PARAMETER: &str = "(sampler2D tex, ";
    let helpers: Vec<String> = body.iter().filter_map(|l| {
        let head = l.split_once(PARAMETER)?.0;
        Some(head.split_whitespace().last()?.to_owned())
    }).collect();
    let mut inside = false;
    for line in body {
        for helper in &helpers {
            *line = line.replace(&format!("{helper}(u_image, "), &format!("{helper}("));
            *line = line.replace(&format!("{helper}(tex, "), &format!("{helper}("));
        }
        if line.contains(PARAMETER) {
            *line = line.replace(PARAMETER, "(");
            inside = true;
        } else if inside {
            *line = line.replace("(tex,", "(u_image,");
            inside = !line.starts_with('}');
        }
    }
}

/// The few lines of Paper's that WGSL or a graphics API reads differently.
fn portable(line: &str) -> String {
    line.replace("gl_FragCoord.xy", "sheet_frag_coord()")
        .replace("getImgFrame(v_imageUV, 0.)", "(all(greaterThanEqual(v_imageUV, vec2(0.))) && all(lessThan(v_imageUV, vec2(1.))) ? 1. : 0.)")
        // Halftone CMYK hands its parts to an `inout` one by one, which WGSL allows of an
        // array and not of a vector.
        .replace("vec4 outMask = vec4(0.);", "float outMask[4] = float[4](0., 0., 0., 0.);")
        // Metal drops every colour after the first when Color Panels leaves the loop that
        // copies them early; going round to its end copies the same ones.
        .replace("if (i >= colorsCount) break;", "if (i >= colorsCount) continue;")
}

/// Rewrites Paper's vertex and fragment sources for naga. `mipmaps`: the picture has them.
pub fn rewrite(vertex: &str, fragment: &str, mipmaps: bool) -> Result<Rewritten, RewriteError> {
    let vs = split(vertex)?;
    let mut fs = split(fragment)?;
    without_sampler_arguments(&mut fs.body);
    let mut block = Block::default();
    for (name, ty) in vs.uniforms.iter().chain(&fs.uniforms) {
        block.push(name, *ty);
    }
    // Paper sets these on every shader whether or not its source names them.
    for (name, ty) in [("u_time", Ty::Float), ("u_resolution", Ty::Vec2), ("u_pixelRatio", Ty::Float)] {
        block.push(name, ty);
    }
    for s in &fs.samplers {
        block.push(&format!("{s}AspectRatio"), Ty::Float);
    }
    block.finish();
    let header = format!("#version 450\n{}", block.glsl());

    // DX12 also matches packed registers. Mirror the entire vertex signature in
    // order, including varyings a particular fragment does not read.
    let mut v = header.clone();
    let mut f = header;
    let mut location = 0;
    v.push_str("const vec2 SHEET_QUAD[6] = vec2[6](vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0), vec2(-1.0, 1.0), vec2(1.0, -1.0), vec2(1.0, 1.0));\n");
    for line in &vs.body {
        let t = line.trim();
        if t.contains("in vec4 a_position") {
            continue;
        }
        if let Some(decl) = varying(t, "out") {
            v.push_str(&format!("layout(location = {location}) out {decl}\n"));
            f.push_str(&format!("layout(location = {location}) in {decl}\n"));
            location += 1;
            continue;
        }
        v.push_str(&line.replace("gl_Position = a_position;", "gl_Position = vec4(SHEET_QUAD[gl_VertexIndex], 0.0, 1.0);"));
        v.push('\n');
    }

    for (i, s) in fs.samplers.iter().enumerate() {
        f.push_str(&format!("layout(set = 0, binding = {}) uniform texture2D {s}_t;\n", 1 + 2 * i));
        f.push_str(&format!("layout(set = 0, binding = {}) uniform sampler {s}_s;\n", 2 + 2 * i));
        // A texture with one mip needs no derivatives, which force FXC to
        // unroll the nested sampling loops in Voronoi and Dot Orbit.
        if mipmaps && s == "u_image" {
            f.push_str(&format!("vec4 sheet_sample_{s}(vec2 uv) {{ return texture(sampler2D({s}_t, {s}_s), uv); }}\n"));
        } else {
            f.push_str(&format!("vec4 sheet_sample_{s}(vec2 uv) {{ return textureLod(sampler2D({s}_t, {s}_s), uv, 0.0); }}\n"));
        }
    }
    // Rows count from the bottom in Paper's canvas and from the top here.
    f.push_str("vec2 sheet_frag_coord() { return vec2(gl_FragCoord.x, u_resolution.y - gl_FragCoord.y); }\n");
    for line in &fs.body {
        let t = line.trim();
        if varying(t, "in").is_some() {
            continue;
        }
        if t.starts_with("out vec4 ") {
            f.push_str(&format!("layout(location = 0) {t}\n"));
            continue;
        }
        let mut l = portable(line);
        for s in &fs.samplers {
            l = l.replace(&format!("texture({s},"), &format!("sheet_sample_{s}("));
            for call in ["textureLod", "textureGrad", "textureSize"] {
                l = l.replace(&format!("{call}({s},"), &format!("{call}(sampler2D({s}_t, {s}_s),"));
            }
        }
        f.push_str(&l);
        f.push('\n');
    }
    Ok(Rewritten { vertex: v, fragment: f, block, samplers: fs.samplers })
}

/// Every uniform the two stages declare, once each, without the samplers.
pub(crate) fn uniforms(vertex: &str, fragment: &str) -> Vec<(String, Ty)> {
    let mut out: Vec<(String, Ty)> = Vec::new();
    for source in [vertex, fragment] {
        let Ok(stage) = split(source) else { continue };
        for (name, ty) in stage.uniforms.into_iter().chain(stage.samplers.into_iter().map(|s| (format!("{s}AspectRatio"), Ty::Float))) {
            if out.iter().all(|(known, _)| *known != name) {
                out.push((name, ty));
            }
        }
    }
    out
}

pub(crate) fn samplers(fragment: &str) -> Vec<String> {
    split(fragment).map(|s| s.samplers).unwrap_or_default()
}

/// Both stages as functions of one fragment shader, `sheet_vertex` then `sheet_fragment`, with
/// the varyings as globals between them.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn stages(vertex: &str, fragment: &str, samplers: &[String]) -> Result<String, RewriteError> {
    let mut out = String::new();
    for line in &split(vertex)?.body {
        let t = line.trim();
        if t.contains("in vec4 a_position") {
            continue;
        }
        match varying(t, "out") {
            Some(decl) => out.push_str(decl),
            None => out.push_str(&line
                .replace("void main()", "void sheet_vertex()")
                .replace("gl_Position = a_position;", "vec2 position = vec2(sheet_at.x * 2. - 1., 1. - sheet_at.y * 2.);")
                .replace("gl_Position.xy", "position")),
        }
        out.push('\n');
    }
    let mut fs = split(fragment)?;
    without_sampler_arguments(&mut fs.body);
    for line in &fs.body {
        let t = line.trim();
        if varying(t, "in").is_some() {
            continue;
        }
        if t.starts_with("out vec4 ") {
            out.push_str(&format!("layout(location = 0) {t}\n"));
            continue;
        }
        let mut l = portable(line).replace("void main()", "void sheet_fragment()");
        for s in samplers {
            for (call, helper) in [("texture", "sample"), ("textureLod", "lod"), ("textureGrad", "grad"), ("textureSize", "size")] {
                l = l.replace(&format!("{call}({s},"), &format!("sheet_{helper}_{s}("));
            }
        }
        out.push_str(&l);
        out.push('\n');
    }
    Ok(out)
}

/// The block's bytes for `values`; members without a value stay zero.
pub fn pack(block: &Block, values: &BTreeMap<String, crate::Uniform>) -> Vec<u8> {
    use crate::Uniform;
    let mut buf = vec![0u8; block.size];
    let mut put = |at: usize, v: f32| {
        if at + 4 <= buf.len() {
            buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
    };
    for m in &block.members {
        let Some(v) = values.get(&m.name) else { continue };
        match (m.ty, v) {
            (Ty::Float | Ty::Bool, Uniform::Float(x)) => put(m.offset, *x),
            (Ty::Vec2, Uniform::Vec2(x)) => x.iter().enumerate().for_each(|(i, c)| put(m.offset + 4 * i, *c)),
            (Ty::Vec4, Uniform::Vec4(x)) => x.iter().enumerate().for_each(|(i, c)| put(m.offset + 4 * i, *c)),
            (Ty::Vec4Array(n), Uniform::Vec4s(list)) => {
                for (k, x) in list.iter().take(n).enumerate() {
                    x.iter().enumerate().for_each(|(i, c)| put(m.offset + 16 * k + 4 * i, *c));
                }
            }
            _ => {}
        }
    }
    buf
}
