//! Writes the spike document's JSON and its native capture, for comparing with the browser.
//!
//! `cargo run -p sheet-wasm --example spike -- out.json out.png`

use std::sync::Arc;

use sheet_model::{Document, PageSize, Transaction};
use sheet_render::{CaptureOptions, ImageFormat, Images};

const WIDTH: f32 = 560.0;
const HEIGHT: f32 = 400.0;

fn sample() -> Document {
    let mut doc = Document::empty("spike", "Spike", 0.0);
    doc.metadata.page = Some(PageSize { width: WIDTH as f64, height: HEIGHT as f64 });
    let html = r#"<style>
      .card { position:absolute; left:24px; top:20px; width:432px; height:280px; border-radius:16px; background: linear-gradient(135deg, #1e3a8a, #38bdf8); overflow:hidden }
      h1 { font: 600 28px Inter; color: #ffffff; margin: 20px 24px }
      p { font: 15px/22px Inter; color: #e0f2fe; margin: 0 24px }
      .dot { position:absolute; left:360px; top:210px; width:44px; height:44px; border-radius:22px; background:#f472b6 }
    </style>
    <div class="card">
      <h1>Sheet in the browser</h1>
      <p>One document, its CSS and layout, painted on a canvas.</p>
      <div class="dot"></div>
    </div>"#;
    let import = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
    doc.apply(&Transaction::new("Spike", import.operations)).expect("insert").document
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let json_path = args.get(1).map(String::as_str).unwrap_or("spike.json");
    let png_path = args.get(2).map(String::as_str).unwrap_or("spike.png");
    let doc = sample();
    std::fs::write(json_path, doc.to_json()).expect("write JSON");
    let images = Images::default();
    let shot = sheet_render::capture(
        Arc::new(doc),
        &CaptureOptions { root: None, width: WIDTH, pixel_ratio: 1.0, format: ImageFormat::Png, images: &images },
    )
    .expect("native capture");
    std::fs::write(png_path, &shot.bytes).expect("write PNG");
    println!("wrote {json_path} and {png_path} ({}x{})", shot.width, shot.height);
}
