//! Vector exports embed drawn images, so a browser asks the owner's desktop for them too.

use std::sync::Arc;

use sheet_model::Document;

use crate::capture::{CaptureError, CaptureOptions};

pub struct VectorExport {
    pub svg: String,
}

pub fn svg(_: Arc<Document>, _: &CaptureOptions<'_>) -> Result<VectorExport, CaptureError> {
    Err(CaptureError::Unavailable)
}

pub fn pdf(_: Arc<Document>, _: &CaptureOptions<'_>) -> Result<Vec<u8>, CaptureError> {
    Err(CaptureError::Unavailable)
}
