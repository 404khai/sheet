//! Play owns the orbit, clock, and replaceable pixels. A single queued view per
//! scene lets pointer input outrun rendering without building up stale frames.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rune::{Drag, Phase, Pixels, Tx};
use sheet_model::{
    NodeId,
    three::{ATTRIBUTE, Scene},
};
use sheet_render::{
    Images, Media, MediaFrame,
    paint::BoxTransform,
    three::{Renderer, View, resolution},
};

use super::{Editor, Frame, clipped_rect};

#[derive(Default)]
pub(crate) struct Scenes {
    layers: HashMap<NodeId, Layer>,
    drag: Option<(NodeId, View)>,
    pub hidden: bool,
}

struct Layer {
    data: String,
    size: [u32; 2],
    start: f64,
    animated: bool,
    view: View,
    frames: Arc<Frames>,
}

#[derive(Clone, Copy, PartialEq)]
struct Request {
    size: [u32; 2],
    view: View,
}

struct Frames {
    pixels: Pixels,
    renderer: Mutex<Renderer>,
    pending: Mutex<Option<Request>>,
}

impl Layer {
    fn new(data: &str, size: [u32; 2], start: f64, images: &Images) -> Option<Self> {
        let scene = Scene::parse(data).ok()?;
        let animated = scene.animated();
        let mut renderer = Renderer::new(scene);
        let view = View::default();
        let poster = images.three_poster(data);
        let refresh = poster.as_ref().is_some_and(|p| {
            let (w, h) = p.size();
            w < size[0] || h < size[1] || (w * size[1]).abs_diff(h * size[0]) > w.max(h)
        });
        let pixels = poster.unwrap_or_else(|| renderer.render(size, view));
        let layer = Self {
            data: data.into(),
            size,
            start,
            animated,
            view,
            frames: Arc::new(Frames { pixels, renderer: Mutex::new(renderer), pending: Mutex::new(None) }),
        };
        if refresh {
            layer.draw();
        }
        Some(layer)
    }

    fn draw(&self) {
        let Ok(mut pending) = self.frames.pending.lock() else { return };
        if pending.replace(Request { size: self.size, view: self.view }).is_some() {
            return;
        }
        drop(pending);
        self.frames.schedule();
    }
}

impl Frames {
    fn schedule(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let result = sheet_render::workers::spawn_background(move || {
            let Some(frames) = weak.upgrade() else { return };
            let Some(request) = frames.pending.lock().ok().and_then(|v| *v) else { return };
            let Ok(mut renderer) = frames.renderer.lock() else { return };
            renderer.present(request.size, request.view, &frames.pixels);
            drop(renderer);
            let Ok(mut pending) = frames.pending.lock() else { return };
            if *pending == Some(request) {
                *pending = None;
            } else {
                // Yield the worker to other layers before taking the latest pose.
                drop(pending);
                frames.schedule();
            }
        });
        if result.is_err() && let Ok(mut pending) = self.pending.lock() {
            *pending = None;
        }
    }
}

impl Scenes {
    pub fn any(&self) -> bool {
        !self.layers.is_empty()
    }

    pub fn sync(&mut self, frame: &Frame, root: &str, ids: &[NodeId], clock: f64, images: &Images) {
        if ids.is_empty() && self.layers.is_empty() {
            return;
        }
        let (doc, styled, layout) = frame;
        let mut old = std::mem::take(&mut self.layers);
        let Some(&root_index) = layout.by_node.get(root) else { return };
        // The visibility walk includes the selected root's transform. Compare
        // against its own painted box, excluding any overflowing descendants.
        let root_box = &layout.boxes[root_index];
        let viewport = BoxTransform::new(root_box.rect, &styled.nodes[root_box.styled].style).bounds(root_box.rect);
        let visible = |id: &str| {
            let b = &layout.boxes[*layout.by_node.get(id)?];
            // Walk outwards. A parent's overflow clips in its local box before
            // the parent's transform maps the result into the next space.
            let mut rect = b.rect;
            for i in std::iter::successors(Some(b.styled), |&i| styled.nodes[i].parent) {
                let node = &styled.nodes[i];
                let s = &node.style;
                if !s.visible || s.opacity <= 0.001 {
                    return None;
                }
                if let Some(&j) = node.node_id().and_then(|id| layout.by_node.get(id)) {
                    let [mut x, mut y, mut w, mut h] = layout.boxes[j].rect;
                    if s.overflow_x == super::Overflow::Visible {
                        [x, w] = [rect[0], rect[2]];
                    }
                    if s.overflow_y == super::Overflow::Visible {
                        [y, h] = [rect[1], rect[3]];
                    }
                    rect = clipped_rect(rect, [x, y, w, h])?;
                    if !s.transforms().is_empty() {
                        rect = BoxTransform::new(layout.boxes[j].rect, s).bounds(rect);
                    }
                    if j == root_index {
                        break;
                    }
                }
            }
            clipped_rect(rect, viewport)?;
            Some(b.rect)
        };
        // Share the budget so a large first layer cannot starve the next one.
        let visible: Vec<_> = ids.iter().filter_map(|id| Some((id, visible(id)?))).take(16).collect();
        let demand = |w: f32, h: f32| (w * h * 1.5 * 1.5).clamp(4096., 900_000.);
        let total: f32 = visible.iter().map(|(_, [_, _, w, h])| demand(*w, *h)).sum();
        let share = (1_500_000. / total).min(1.);
        for (id, [_, _, w, h]) in visible {
            let Some(data) = doc.element(id).and_then(|n| n.attributes.get(ATTRIBUTE)) else { continue };
            let size = resolution(w, h, 1.5, demand(w, h) * share);
            let layer = match old.remove(id).filter(|l| l.data == *data) {
                Some(mut layer) => {
                    if layer.size != size {
                        layer.size = size;
                        layer.draw();
                    }
                    layer
                }
                None => {
                    let Some(layer) = Layer::new(data, size, clock, images) else { continue };
                    layer
                }
            };
            self.layers.insert(id.clone(), layer);
        }
    }

    pub fn drag(&mut self, hit: Option<&str>, drag: &Drag) -> bool {
        if drag.phase == Phase::Down {
            self.drag = hit.and_then(|id| Some((id.to_owned(), self.layers.get(id)?.view)));
            return self.drag.is_some();
        }
        let Some((id, start)) = &self.drag else { return false };
        if let Some(layer) = self.layers.get_mut(id) {
            let (dx, dy) = if drag.cancelled() { (0., 0.) } else { (drag.dx, drag.dy) };
            let view = View { yaw: start.yaw - dx * 0.01, pitch: (start.pitch - dy * 0.01).clamp(-1.55, 1.55), ..layer.view };
            if view != layer.view {
                layer.view = view;
                layer.draw();
            }
        }
        if drag.phase != Phase::Move {
            self.drag = None;
        }
        true
    }

    pub fn wheel(&mut self, id: &str, dy: f32) -> bool {
        let Some(layer) = self.layers.get_mut(id) else { return false };
        layer.view.zoom = (layer.view.zoom * (-dy * 0.002).exp()).clamp(0.25, 4.);
        layer.draw();
        true
    }

    pub fn step(&mut self, clock: f64, tx: &mut Tx, reduced: bool) {
        if self.hidden || reduced {
            return;
        }
        for layer in self.layers.values_mut().filter(|l| l.animated) {
            let time = (clock - layer.start) as f32;
            let tick = 1. / 60.;
            if time - layer.view.seconds >= tick - 0.0005 {
                layer.view.seconds = time;
                layer.draw();
            }
            tx.wake_after(Duration::from_secs_f32((layer.view.seconds + tick - time).clamp(0., tick)));
        }
    }
}

impl Media for Editor {
    fn tracking(&self, id: &str) -> Option<&sheet_render::form::Tracking> {
        let super::touch::Touch::Adjust { id: active, thumb, .. } = self.prototype.as_ref()?.touch.as_ref()? else { return None };
        if active == id { thumb.as_ref() } else { None }
    }

    fn frame(&self, id: &str) -> Option<MediaFrame> {
        if let Some(layer) = self.prototype.as_ref().and_then(|p| p.scenes.layers.get(id)) {
            return Some(MediaFrame::Pixels(layer.frames.pixels.clone()));
        }
        self.shader_frames.frame(id)
    }

    fn is_shader(&self, id: &str) -> bool {
        self.prototype.as_ref().is_none_or(|p| !p.scenes.layers.contains_key(id))
    }
}

#[cfg(test)]
mod tests;
