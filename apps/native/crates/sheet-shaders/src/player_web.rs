//! A page draws its shaders as [`crate::element`]s, so no frames are made elsewhere.

use std::collections::HashMap;

use rune::Pixels;

#[derive(Clone, Default)]
pub struct Frames {
    pub nodes: HashMap<String, Pixels>,
    pub gallery: HashMap<&'static str, Pixels>,
}
