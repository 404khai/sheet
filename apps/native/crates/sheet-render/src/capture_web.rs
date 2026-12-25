use super::*;

pub use crate::image_issues::{SkippedImage, export_image_issues};

pub fn box_pixels(_: &Document, _: &StyledTree, _: &Layout, _: &crate::Images, _: usize, _: rune::Color, _: rune::Env) -> Option<rune::Pixels> {
    None
}

pub(super) fn draw_observed<T>(mut scene: Scene, ratio: f32, format: ImageFormat, transparent: bool, inspect: impl FnOnce(&Scene, &crate::images::Painted) -> T) -> Result<(Captured, T), CaptureError> {
    let (width, height) = scene.prepare_output(ratio)?;
    let size = (scene.region[2], scene.region[3]);
    let mut rt = Runtime::new(scene, view, size, rune::Env::new(false, ratio));
    rt.set_transparent(transparent);
    let Drawn { mut rgba, approximate, .. } = draw_cpu_pixels(&mut rt, width, height, transparent)?;
    if transparent { straight_alpha(&mut rgba); }
    let bytes = encode(&rgba, width, height, format)?;
    Ok((Captured { bytes, width, height, format, approximate }, inspect(&rt.state, &Default::default())))
}

pub mod review {
    use super::*;
    pub use crate::comparison::{Change, Comparison, Frame};

    pub fn compare(_: Arc<Document>, _: &crate::Images, _: Arc<Document>, _: &crate::Images) -> Result<Comparison, CaptureError> {
        Err(CaptureError::Cpu("Comparison needs the desktop".into()))
    }
}
