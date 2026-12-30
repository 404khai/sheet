//! An editable WGSL fragment function per fill. The Paper preset supplies a
//! straight-alpha sRGB pixel, so a function can grade it or draw from scratch.
//! Only the validated, re-emitted function library is linked into either renderer.
use std::sync::Arc;
use serde_json::{Value, json};
use crate::{Param, ParamKind, ParamValue, Params, Shader};

pub const ATTRIBUTE: &str = "data-shader-wgsl";
pub const STARTER: &str = r#"// base is the preset colour. uv runs from (0, 0) to (1, 1).
// t is time in seconds. res is the size in pixels.
// @param name="highlight" type="color" default=#ffffff
// @param name="shadow" type="color" default=#000000
// @param name="contrast" type="float" default=1 min=0 max=3
// @param name="dispersion" type="float" default=0 min=0 max=1

fn shade(uv: vec2f, t: f32, res: vec2f) -> vec4f {
    let light = u_params[0];
    let dark = u_params[1];
    let contrast = u_params[2].x;
    let shift = u_params[3].x * sin(uv.y * 12.0 + t);
    let rgb = (base.rgb - 0.5) * contrast + 0.5;
    let bands = rgb + vec3f(shift, 0.0, -shift);
    let tint = mix(dark.rgb, light.rgb, bands);
    let alpha = mix(dark.a, light.a, rgb.g);
    return vec4f(tint, base.a * alpha);
}"#;

const LIMIT: usize = 8;
const MAX_CALLS: usize = 256;
const ABI: &str = "
var<private> base: vec4f;
var<private> u_params: array<vec4f, 8>;
fn sheet_finish(pixel: vec4f, pos: vec2f, clock: f32, size: vec2f, values: array<vec4f, 8>) -> vec4f {
    base = vec4f(pixel.rgb / max(pixel.a, 0.00001), pixel.a);
    u_params = values;
    let result = clamp(shade(pos, clock, size), vec4f(0.0), vec4f(1.0));
    return vec4f(result.rgb * result.a, result.a);
}
";

#[derive(Clone, Debug, PartialEq)]
pub struct Custom {
    pub source: Arc<str>,
    pub params: Vec<Param>,
    pub labels: Vec<String>,
    pub(crate) library: String,
}

fn annotation(line: &str) -> Result<(Param, String), String> {
    let mut fields = std::collections::BTreeMap::new();
    let mut tail = line.trim();
    while !tail.is_empty() {
        let (key, rest) = tail.split_once('=').ok_or("Expected name=value in @param")?;
        let rest = rest.trim_start();
        let (value, next) = if let Some(quoted) = rest.strip_prefix('"') {
            quoted.split_once('"').ok_or("Unclosed quote in @param")?
        } else {
            rest.split_once(char::is_whitespace).unwrap_or((rest, ""))
        };
        fields.insert(key.trim(), value);
        tail = next.trim_start();
    }
    let get = |key| fields.get(key).copied();
    let name = get("name").filter(|s| !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .ok_or("Give each @param a name with letters, digits or underscores")?;
    let number = |key, fallback: f64| match get(key) {
        None => Ok(fallback),
        Some(s) => s.parse::<f64>().ok().filter(|v| v.is_finite() && v.abs() <= 1e9).ok_or("Expected a finite @param number"),
    };
    let (kind, default, min, max) = match get("type").unwrap_or("float") {
        "float" => {
            let (min, max) = (number("min", 0.)?, number("max", 1.)?);
            if min >= max { return Err("The minimum must be below the maximum".into()); }
            (ParamKind::Number, json!(number("default", min)?.clamp(min, max)), Some(min), Some(max))
        }
        "color" => {
            let color = get("default").unwrap_or("#ffffff");
            if color.len() > 64 || !matches!(sheet_css::color::parse_color(color), Some(sheet_css::color::ColorValue::Rgba(_))) {
                return Err("Expected a CSS colour in @param".into());
            }
            (ParamKind::Color, json!(color), None, None)
        }
        "bool" => (ParamKind::Toggle, json!(get("default").unwrap_or("false").parse::<bool>().map_err(|_| "Expected true or false")?), None, None),
        _ => return Err("Use float, color or bool for @param".into()),
    };
    let step = if get("step").is_some() {
        let step = number("step", 0.01)?;
        if step < 0.0001 { return Err("Use a step of at least 0.0001".into()); }
        Some(step)
    } else { None };
    let param = Param { key: format!("custom.{name}"), kind, default, min, max, step, options: vec![], uniform: None, table: Default::default() };
    Ok((param, get("label").unwrap_or(name).to_owned()))
}

impl Custom {
    pub fn parse(source: &str) -> Result<Arc<Self>, String> {
        // Layout, asset discovery and the player can read the same node many
        // times. Hold a few recent programs, never a document or its pictures.
        thread_local! {
            static PROGRAMS: std::cell::RefCell<std::collections::VecDeque<Arc<Custom>>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
        }
        if let Some(hit) = PROGRAMS.with_borrow(|cache| cache.iter().find(|p| p.source.as_ref() == source).cloned()) { return Ok(hit); }
        let program = Self::compile(source)?;
        PROGRAMS.with_borrow_mut(|cache| {
            if cache.len() >= 16 { cache.pop_front(); }
            cache.push_back(program.clone());
        });
        Ok(program)
    }

    fn compile(source: &str) -> Result<Arc<Self>, String> {
        if source.len() > 65536 { return Err("Keep the WGSL under 64 KiB".into()); }
        let mut params: Vec<Param> = Vec::new();
        let mut labels = Vec::new();
        for (i, line) in source.lines().enumerate() {
            let Some(line) = line.trim().strip_prefix("//").and_then(|s| s.trim().strip_prefix("@param ")) else { continue };
            let (param, label) = annotation(line).map_err(|e| format!("{}: {e}", i + 1))?;
            if params.len() == LIMIT { return Err("Use at most eight @param controls".into()); }
            if params.iter().any(|p| p.key == param.key) { return Err(format!("{}: Duplicate @param name", i + 1)); }
            params.push(param);
            labels.push(label);
        }
        // Append the interface so error line numbers match the editor.
        let full = format!("{source}\n{ABI}");
        let mut module = naga::front::wgsl::parse_str(&full).map_err(|e| e.emit_to_string(&full))?;
        if module.global_variables.len() != 2 || !module.entry_points.is_empty() || !module.overrides.is_empty()
            || module.functions.len() > 64 || module.types.iter().any(|(_, ty)| matches!(ty.inner, naga::TypeInner::Array { size: naga::ArraySize::Constant(n), .. } if n.get() > 256))
        {
            return Err("Use only WGSL functions, constants and small local arrays".into());
        }
        // Private names are isolated from the generated Paper program and ABI entry.
        for (_, f) in module.functions.iter_mut() {
            if f.name.as_deref() != Some("sheet_finish") {
                if let Some(name) = &mut f.name { name.insert_str(0, "sheet_user_"); }
                for arg in &mut f.arguments {
                    if let Some(name) = &mut arg.name { name.insert_str(0, "sheet_user_"); }
                }
                for (_, local) in f.local_variables.iter_mut() {
                    if let Some(name) = &mut local.name { name.insert_str(0, "sheet_user_"); }
                }
            }
        }
        for (_, c) in module.constants.iter_mut() {
            if let Some(name) = &mut c.name { name.insert_str(0, "sheet_user_"); }
        }
        let mut type_prefix = String::from("sheet_user_");
        while module.types.iter().any(|(_, ty)| ty.name.as_deref().is_some_and(|n| n.starts_with(&type_prefix))) {
            type_prefix.push('_');
        }
        let named_types: Vec<_> = module.types.iter().filter_map(|(h, ty)| ty.name.as_ref().map(|_| (h, ty.clone()))).collect();
        for (h, mut ty) in named_types {
            if let Some(name) = &mut ty.name { name.insert_str(0, &type_prefix); }
            module.types.replace(h, ty);
        }
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module).map_err(|e| e.emit_to_string(&full))?;
        let Some((entry, _)) = module.functions.iter().find(|(_, f)| f.name.as_deref() == Some("sheet_finish")) else {
            return Err("Missing shade function".into());
        };
        if !info[entry].available_stages.contains(naga::valid::ShaderStages::FRAGMENT) {
            return Err("Use only fragment-stage WGSL inside shade".into());
        }
        let mut memo = std::collections::HashMap::new();
        if expanded_calls(&module, entry, &mut memo) > MAX_CALLS {
            return Err("Too many helper function calls".into());
        }
        let library = naga::back::wgsl::write_string(&module, &info, naga::back::wgsl::WriterFlags::empty()).map_err(|e| e.to_string())?;
        // Naga lowers for/while to loop. Budget all loops together per fragment,
        // including nested loops and loops in helpers, even in imported designs.
        let mut fuel = String::from("sheet_fuel");
        while library.contains(&fuel) {
            fuel.push('_');
        }
        let library = format!("var<private> {fuel}: u32 = 4096u;\n{}", guard_loops(&library, &fuel));
        let checked = naga::front::wgsl::parse_str(&library).map_err(|e| e.emit_to_string(&library))?;
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&checked)
            .map_err(|e| e.emit_to_string(&library))?;
        Ok(Arc::new(Custom { source: source.into(), params, labels, library }))
    }

    pub fn is_identity(&self, params: &Params) -> bool {
        self.source.as_ref() == STARTER && self.params.iter().all(|p| params.get(&p.key) == Some(&crate::parse_param(p, None)))
    }

    pub fn values(&self, params: &Params) -> Vec<[f32; 4]> {
        self.params.iter().map(|p| match params.get(&p.key) {
            Some(ParamValue::Color(c)) => crate::shader_color(c),
            Some(ParamValue::Toggle(v)) => [f32::from(u8::from(*v)), 0., 0., 0.],
            _ => [params.number(&p.key) as f32, 0., 0., 0.],
        }).collect()
    }
}

fn guard_loops(wgsl: &str, fuel: &str) -> String {
    const NEEDLE: &str = "loop {";
    let guard = format!("loop {{ if {fuel} == 0u {{ break; }} {fuel} -= 1u;");
    let mut out = String::with_capacity(wgsl.len() + 64);
    let mut rest = wgsl;
    while let Some(at) = rest.find(NEEDLE) {
        let prev = rest[..at].bytes().next_back();
        let is_ident = prev.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_');
        out.push_str(&rest[..at]);
        out.push_str(if is_ident { NEEDLE } else { &guard });
        rest = &rest[at + NEEDLE.len()..];
    }
    out.push_str(rest);
    out
}

fn block_calls(block: &naga::Block, out: &mut Vec<naga::Handle<naga::Function>>) {
    for stmt in block {
        match stmt {
            naga::Statement::Call { function, .. } => out.push(*function),
            naga::Statement::Block(inner) => block_calls(inner, out),
            naga::Statement::If { accept, reject, .. } => {
                block_calls(accept, out);
                block_calls(reject, out);
            }
            naga::Statement::Switch { cases, .. } => {
                for case in cases {
                    block_calls(&case.body, out);
                }
            }
            naga::Statement::Loop { body, continuing, .. } => {
                block_calls(body, out);
                block_calls(continuing, out);
            }
            _ => {}
        }
    }
}

fn expanded_calls(
    module: &naga::Module,
    handle: naga::Handle<naga::Function>,
    memo: &mut std::collections::HashMap<naga::Handle<naga::Function>, usize>,
) -> usize {
    if let Some(&count) = memo.get(&handle) {
        return count;
    }
    let mut direct = Vec::new();
    block_calls(&module.functions[handle].body, &mut direct);
    let mut total = 0usize;
    for callee in direct {
        total = total.saturating_add(1).saturating_add(expanded_calls(module, callee, memo));
    }
    memo.insert(handle, total);
    total
}

impl Shader {
    pub fn with_custom(&self, raw: &Value, custom: Option<Arc<Custom>>) -> Params {
        let mut result = self.parse_params(raw);
        if let Some(program) = &custom {
            result.values.extend(program.params.iter().map(|p| (p.key.clone(), crate::parse_param(p, raw.get(&p.key)))));
        }
        result.custom = custom;
        result
    }
}
