//! A page cannot read a frame back from its GPU while it waits, so a browser asks the owner's
//! desktop for its images. These are the types both sides name them with.

use std::io::Cursor;
use std::sync::Arc;

use sheet_layout::Layout;
use sheet_css::StyledTree;
use sheet_model::Document;

use crate::DisplayLists;

pub use crate::image_issues::{SkippedImage, export_image_issues};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Webp,
}

#[derive(Clone)]
pub struct CaptureOptions<'a> {
    pub root: Option<&'a str>,
    pub width: f32,
    pub pixel_ratio: f32,
    pub format: ImageFormat,
    pub images: &'a crate::Images,
}

#[derive(Clone, Debug)]
pub struct Captured {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug)]
pub enum CaptureError {
    Unavailable,
    Encode(String),
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::Unavailable => f.write_str("a browser cannot draw this image itself"),
            CaptureError::Encode(e) => write!(f, "the image could not be read or written ({e})"),
        }
    }
}

impl std::error::Error for CaptureError {}

pub fn capture(_: Arc<Document>, _: &CaptureOptions<'_>) -> Result<Captured, CaptureError> {
    Err(CaptureError::Unavailable)
}

pub fn thumbnail_prepared(_: Arc<Document>, _: (StyledTree, Layout, DisplayLists), _: (f32, f32), _: f32, _: f32, _: &crate::Images) -> Result<Option<rune::Pixels>, CaptureError> {
    Err(CaptureError::Unavailable)
}

pub fn box_pixels(_: &Document, _: &StyledTree, _: &Layout, _: &crate::Images, _: usize, _: rune::Color, _: rune::Env) -> Option<rune::Pixels> {
    None
}

pub fn encode_png(pixels: &rune::Pixels) -> Result<Vec<u8>, CaptureError> {
    let (w, h, rgba) = pixels.to_rgba().ok_or_else(|| CaptureError::Encode("the image holds no pixels".into()))?;
    let image = image::RgbaImage::from_raw(w, h, rgba).ok_or_else(|| CaptureError::Encode("the image is incomplete".into()))?;
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).map_err(|e| CaptureError::Encode(e.to_string()))?;
    Ok(out.into_inner())
}

pub fn decode_png(bytes: &[u8]) -> Result<rune::Pixels, CaptureError> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).map_err(|e| CaptureError::Encode(e.to_string()))?.into_rgba8();
    Ok(rune::Pixels::from_rgba(image.width(), image.height(), image.into_raw()))
}

pub mod review {
    use super::*;
    pub use crate::comparison::{Change, Comparison, Frame};

    pub fn compare(_: Arc<Document>, _: &crate::Images, _: Arc<Document>, _: &crate::Images) -> Result<Comparison, CaptureError> {
        Err(CaptureError::Unavailable)
    }
}
