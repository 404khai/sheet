//! Emit only numeric drawing inputs for a built-in program and an optional
//! foreground mask. Raw attributes, node IDs and source code stay in Sheet.
use std::sync::Arc;
use serde_json::{Value, json};
use sheet_render::capture::PagePreview;
use sheet_shaders::Uniform;

pub(super) fn response(preview: &PagePreview, slot: usize) -> Result<Arc<[u8]>, u16> {
    let surface = preview.surfaces.get(slot).ok_or(404u16)?;
    let Some(mask) = preview.shader_mask(surface).map_err(|_| 503u16)? else {
        return Ok(Arc::from(&b"null\n"[..]));
    };
    let uniforms = surface.program.uniforms(&surface.params).into_iter().map(|(key, uniform)| {
        let value = match uniform {
            Uniform::Float(x) => json!(x),
            Uniform::Vec2(v) => json!(v),
            Uniform::Vec4(v) => json!(v),
            Uniform::Vec4s(colors) => json!(colors.as_flattened()),
        };
        (key, value)
    }).collect::<serde_json::Map<String, Value>>();
    let header = json!({
        "program": surface.program.name, "speed": surface.params.number("speed"), "frame": surface.params.number("frame"),
        "size": surface.size, "corners": surface.corners, "uniforms": uniforms,
    });
    let mut bytes = header.to_string().into_bytes();
    bytes.push(b'\n');
    bytes.extend_from_slice(&mask);
    Ok(bytes.into())
}
