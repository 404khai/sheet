//! Sheet's shared-link viewer. The page is one canvas: Rune draws the design with the desktop's
//! own cascade, layout and painting, and the owner's edits arrive as changes to the document.

mod camera;
#[cfg(target_arch = "wasm32")]
mod net;
mod icons;
mod page;
mod state;
mod theme;
mod view;
#[cfg(test)]
mod tests;

pub use state::{Phase, Viewer};
pub use view::{on_key, poll, view};

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    net::start();
}
