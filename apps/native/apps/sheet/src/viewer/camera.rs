//! Where the page sits in the canvas. The limits and steps match the desktop editor's.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { x: 0.0, y: 0.0, z: 1.0 }
    }
}

impl Camera {
    /// `rect` centred in the canvas, never above actual size.
    pub fn fit([x, y, w, h]: [f32; 4], [width, height]: [f32; 2]) -> Camera {
        let pad = if width < 600.0 { 40.0 } else { 128.0 };
        let z = ((width - pad) / w.max(1.0)).min((height - 128.0) / h.max(1.0)).clamp(0.001, 1.0);
        Camera { x: (width - w * z) / 2.0 - x * z, y: (height - h * z) / 2.0 - y * z, z }
    }

    pub fn pan(self, dx: f32, dy: f32) -> Camera {
        Camera { x: self.x + dx, y: self.y + dy, ..self }
    }

    /// Scales about a canvas point. Zooming in stops where the frame there fills the canvas,
    /// though never short of actual size.
    pub fn zoom(self, factor: f32, [x, y]: [f32; 2], view: [f32; 2], frames: impl DoubleEndedIterator<Item = [f32; 4]>) -> Camera {
        let mut z = (self.z * factor).clamp(0.001, 16.0);
        if z > 1.0 && z > self.z {
            z = z.min(limit(self.page([x, y]), view, frames).max(self.z));
        }
        Camera { x: x + (self.x - x) * z / self.z, y: y + (self.y - y) * z / self.z, z }
    }

    pub fn page(self, [x, y]: [f32; 2]) -> [f32; 2] {
        [(x - self.x) / self.z, (y - self.y) / self.z]
    }
}

fn limit([px, py]: [f32; 2], [width, height]: [f32; 2], frames: impl DoubleEndedIterator<Item = [f32; 4]>) -> f32 {
    let (mut nearest, mut limit) = (f32::INFINITY, 16.0);
    for [x, y, w, h] in frames.rev() {
        let (dx, dy) = ((x - px).max(px - x - w).max(0.0), (y - py).max(py - y - h).max(0.0));
        let distance = dx * dx + dy * dy;
        if distance >= nearest { continue; }
        nearest = distance;
        limit = (width / w).max(height / h).clamp(1.0, 16.0);
        if distance == 0.0 { break; }
    }
    limit
}
