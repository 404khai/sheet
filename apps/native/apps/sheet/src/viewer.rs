//! A public design, drawn by the same Rune app without opening a library or pairing.

mod camera;
#[cfg(target_arch = "wasm32")]
mod net;
mod page;
mod state;
mod view;
#[cfg(test)]
mod tests;

#[cfg(target_arch = "wasm32")]
pub use net::start;
