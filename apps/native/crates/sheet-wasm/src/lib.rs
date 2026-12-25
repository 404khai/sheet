//! A minimal browser viewer: one Sheet document laid out and painted on a WebGPU canvas.
//!
//! The desktop app's capture path reads pixels back from the GPU; a page cannot, so this crate
//! only draws the document and leaves rasterising to the browser's canvas.

use std::sync::Arc;

use rune::{Cx, El, el};
use sheet_css::StyledTree;
use sheet_layout::Layout;
use sheet_model::Document;
use sheet_render::{Images, Paint};

struct Viewer {
    doc: Arc<Document>,
    styled: StyledTree,
    layout: Layout,
    images: Images,
    size: (f32, f32),
}

fn view(s: &Viewer, _cx: &mut Cx<Viewer>) -> El {
    let paint = Paint {
        layout: &s.layout,
        styled: &s.styled,
        doc: &s.doc,
        media: &sheet_render::NoMedia,
        images: &s.images,
        skip: None,
        scale: 1.0,
    };
    let live = |_: &str| None;
    let wrap = |_: &str, _: [f32; 4], _: bool, content: El| content;
    let mut world = el().absolute(0.0, 0.0).size(s.size.0, s.size.1);
    for &root in paint.roots().iter() {
        world = world.child(paint.boxed_with(root, [0.0, 0.0], &live, &wrap).unwrap_or_else(el));
    }
    let stage = s
        .doc
        .stage_color(&None)
        .and_then(sheet_css::color::parse_color)
        .map_or(rune::Color::WHITE, |c| sheet_render::color(c.resolve(sheet_css::Rgba::BLACK)));
    rune::row().w_full().h_full().fill(stage).clip_rounded(0.0).child(world)
}

/// Lays out one document at `size`.
pub fn prepare(json: &str, size: (f32, f32)) -> Result<(Arc<Document>, StyledTree, Layout), String> {
    let doc = Arc::new(Document::parse(json).map_err(|e| e.to_string())?);
    let images = Images::default();
    let (styled, layout) = sheet_render::lay_out_in(&doc, &None, size, &images);
    Ok((doc, styled, layout))
}

#[cfg(target_arch = "wasm32")]
mod web {
    use rune::text::LazyFont;
    use rune::{App, AppSpec};
    use wasm_bindgen::prelude::*;

    use super::{Viewer, view};

    /// Mounts the viewer onto the canvas with `canvas_id` and runs Rune's web event loop.
    ///
    /// `width` and `height` are the CSS pixel viewport the page lays out in.
    #[wasm_bindgen]
    pub fn mount(canvas_id: String, json: String, width: f32, height: f32) -> Result<(), JsValue> {
        let (doc, styled, layout) = super::prepare(&json, (width, height)).map_err(|e| JsValue::from_str(&e))?;
        let images = sheet_render::Images::default();
        let spec = AppSpec::without_init("Sheet", (width, height), view);
        let mut app = App::new(spec)
            .canvas_id(canvas_id)
            .cpu_first(rune::CpuFirst::Off)
            .gpu_loss_policy(rune::GpuLossPolicy::Terminal);
        for face in sheet_render::fonts::FACE_FILES {
            let url = format!("/font/{}", face.file);
            app = if matches!(face.family, "Geist" | sheet_render::fonts::CANVAS_INTER) {
                app.font_url_later(&url)
            } else {
                app.font_url_on_demand_with(LazyFont::for_family(face.family, url))
            };
        }
        let state = Viewer { doc, styled, layout, images, size: (width, height) };
        app.init(move || state).run();
        Ok(())
    }

    /// The mounted canvas as a PNG data URL, read through the browser's canvas snapshot.
    #[wasm_bindgen]
    pub fn export_png(canvas_id: String) -> Result<String, JsValue> {
        use wasm_bindgen::JsCast;
        let document = web_sys::window()
            .ok_or_else(|| JsValue::from_str("no window"))?
            .document()
            .ok_or_else(|| JsValue::from_str("no document"))?;
        let canvas = document
            .get_element_by_id(&canvas_id)
            .ok_or_else(|| JsValue::from_str("no such canvas"))?
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .map_err(|_| JsValue::from_str("element is not a canvas"))?;
        canvas.to_data_url_with_type("image/png").map_err(JsValue::from)
    }
}

#[cfg(target_arch = "wasm32")]
pub use web::{export_png, mount};
