//! The page an edit link opens: the desktop editor, built for the browser.

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    sheet::web::start();
}
