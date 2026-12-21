//! Paper's GLSL ES 3.00 sources rewritten into the GLSL 4.50 naga reads: loose uniforms
//! gathered into one std140 block (shared by both stages so offsets agree), varyings given
//! locations, the noise sampler split into a texture and a sampler, and the quad's corners
//! taken from the vertex index instead of a vertex buffer.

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

/// `in|out vec2 v_name;` → `vec2 v_name;`.
fn varying<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let decl = line.strip_prefix(keyword)?.strip_prefix(' ')?;
    let mut words = decl.split_whitespace();
    words.next()?;
    (words.next()?.starts_with("v_") && words.next().is_none()).then_some(decl)
}

#[derive(Debug)]
pub struct Rewritten {
    pub vertex: String,
    pub fragment: String,
    pub block: Block,
    /// Whether the fragment stage samples the noise texture (bindings 1 and 2).
    pub samples_noise: bool,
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

/// Rewrites Paper's vertex and fragment sources for naga.
pub fn rewrite(vertex: &str, fragment: &str) -> Result<Rewritten, RewriteError> {
    let vs = split(vertex)?;
    let fs = split(fragment)?;
    let mut block = Block::default();
    for (name, ty) in vs.uniforms.iter().chain(&fs.uniforms) {
        block.push(name, *ty);
    }
    // Paper sets these on every shader whether or not its source names them.
    for (name, ty) in [("u_time", Ty::Float), ("u_resolution", Ty::Vec2), ("u_pixelRatio", Ty::Float)] {
        block.push(name, ty);
    }
    if !fs.samplers.is_empty() {
        for s in &fs.samplers {
            block.push(&format!("{s}AspectRatio"), Ty::Float);
        }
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
        // The noise texture has one mip. Implicit derivatives force FXC to
        // unroll the nested sampling loops in Voronoi and Dot Orbit.
        f.push_str(&format!("vec4 sheet_sample_{s}(vec2 uv) {{ return textureLod(sampler2D({s}_t, {s}_s), uv, 0.0); }}\n"));
    }
    for line in &fs.body {
        let t = line.trim();
        if varying(t, "in").is_some() {
            continue;
        }
        if t.starts_with("out vec4 ") {
            f.push_str(&format!("layout(location = 0) {t}\n"));
            continue;
        }
        let mut l = line.clone();
        for s in &fs.samplers {
            l = l.replace(&format!("texture({s},"), &format!("sheet_sample_{s}("));
        }
        f.push_str(&l);
        f.push('\n');
    }
    Ok(Rewritten { vertex: v, fragment: f, block, samples_noise: !fs.samplers.is_empty() })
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
