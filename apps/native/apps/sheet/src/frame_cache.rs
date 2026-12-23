use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{Arc, mpsc};

use rune::Pixels;
use sheet_css::{StyledTree, style::Overflow};
use sheet_layout::{Content, Layout};
use sheet_model::{Document, frames::DeviceFrame};
use sheet_render::{Images, Paint};

pub(crate) const PIXEL_BUDGET: usize = 16 * 1024 * 1024;
const ENTRY_LIMIT: usize = 48;
const QUEUE_LIMIT: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FrameKey {
    pub design: String,
    pub page: Option<String>,
    pub frame: String,
    pub canvas_gen: u64,
    pub frame_gen: u64,
    pub dark: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    frame: FrameKey,
    scale: u32,
}

pub(crate) struct Source {
    pub doc: Arc<Document>,
    pub styled: Arc<StyledTree>,
    pub layout: Arc<Layout>,
    pub images: Images,
}

struct Job {
    key: Key,
    source: Source,
    root: usize,
}

type Raster = (Key, Option<Pixels>);
type Wake = Arc<dyn Fn() + Send + Sync>;

struct Worker {
    jobs: mpsc::SyncSender<Job>,
    results: mpsc::Receiver<Raster>,
}

impl Worker {
    fn start(wake: Wake) -> Option<Self> {
        let (jobs, queue) = mpsc::sync_channel::<Job>(QUEUE_LIMIT);
        let (done, results) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("sheet-frame-cache".into()).spawn(move || {
            sheet_render::workers::background_thread();
            while let Ok(Job { key, source, root }) = queue.recv() {
                let pixels = sheet_render::capture::box_pixels(
                    &source.doc, &source.styled, &source.layout, &source.images, root,
                    key.frame.dark, f32::from_bits(key.scale),
                );
                if done.send((key, pixels)).is_err() { break; }
                wake();
            }
        }).ok()?;
        Some(Self { jobs, results })
    }
}

#[derive(Default)]
struct State {
    worker: Option<Worker>,
    pending: Vec<Key>,
    rasters: VecDeque<Raster>,
    pixels: usize,
}

#[derive(Default)]
pub(crate) struct FrameCache {
    wake: Option<Wake>,
    generation: u64,
    state: RefCell<State>,
}

impl FrameCache {
    pub fn connect(&mut self, wake: Wake) {
        self.wake = Some(wake);
    }

    pub fn enabled(&self) -> bool {
        self.wake.is_some()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn clear(&mut self) {
        self.state.take();
        self.generation += 1;
    }

    pub fn get(&self, frame: &FrameKey, scale: f32) -> Option<Pixels> {
        let mut state = self.state.borrow_mut();
        let matches = |(key, pixels): &Raster| &key.frame == frame && pixels.is_some();
        let exact = state.rasters.iter().rposition(|entry| matches(entry) && entry.0.scale == scale.to_bits());
        let index = exact.or_else(|| state.rasters.iter().rposition(matches))?;
        let entry = state.rasters.remove(index)?;
        let pixels = entry.1.clone();
        state.rasters.push_back(entry);
        pixels
    }

    pub fn request(&self, frame: FrameKey, scale: f32, root: usize, source: impl FnOnce() -> Source) {
        let Some(wake) = &self.wake else { return };
        let mut state = self.state.borrow_mut();
        let key = Key { frame, scale: scale.to_bits() };
        if state.pending.contains(&key) || state.rasters.iter().any(|entry| entry.0 == key) {
            return;
        }
        if state.worker.is_none() {
            state.worker = Worker::start(wake.clone());
        }
        if let Some(worker) = &state.worker
            && worker.jobs.try_send(Job { key: key.clone(), source: source(), root }).is_ok()
        {
            state.pending.push(key);
        }
    }

    pub fn poll(&mut self) -> bool {
        let state = self.state.get_mut();
        let mut changed = false;
        while let Some(result) = state.worker.as_ref().and_then(|worker| worker.results.try_recv().ok()) {
            state.pending.retain(|key| key != &result.0);
            state.pixels += pixel_count(&result.1);
            state.rasters.push_back(result);
            while state.pixels > PIXEL_BUDGET || state.rasters.len() > ENTRY_LIMIT {
                let Some((_, pixels)) = state.rasters.pop_front() else { break };
                state.pixels -= pixel_count(&pixels);
            }
            changed = true;
        }
        if changed { self.generation += 1; }
        changed
    }
}

fn pixel_count(pixels: &Option<Pixels>) -> usize {
    pixels.as_ref().map_or(0, |pixels| {
        let (w, h) = pixels.size();
        w as usize * h as usize
    })
}

pub(crate) fn zoom_tier(zoom: f32) -> f32 {
    if zoom <= 0.625 { 0.5 }
    else if zoom <= 1.25 { 1.0 }
    else if zoom <= 2.5 { 2.0 }
    else { 4.0 }
}

pub(crate) fn raster_size([_, _, w, h]: [f32; 4], scale: f32) -> Option<usize> {
    let (w, h) = ((w * scale).ceil(), (h * scale).ceil());
    ((1.0..=4096.0).contains(&w) && (1.0..=4096.0).contains(&h) && w * h <= 4_194_304.0)
        .then_some((w * h) as usize)
}

pub(crate) fn clips(style: &sheet_css::style::ComputedStyle) -> bool {
    style.overflow_x != Overflow::Visible || style.overflow_y != Overflow::Visible
}

pub(crate) fn eligible(paint: &Paint<'_>, root: usize) -> bool {
    let b = &paint.layout.boxes[root];
    let style = &paint.styled.nodes[b.styled].style;
    // A root backdrop is painted before its own fill, unlike a descendant's backdrop.
    if !style.transforms().is_empty() || style.backdrop_blur() > 0.0 {
        return false;
    }
    let [rx, ry, rw, rh] = b.rect;
    let opaque_backdrop = clips(style) && style.background_color.a >= 0.999 && style.opacity >= 0.999
        && style.radius.iter().all(|r| r.fixed() == Some(0.0));
    let (mut backdrop, mut blur, mut image) = (false, false, false);
    let mut stack = vec![root];
    while let Some(i) = stack.pop() {
        let b = &paint.layout.boxes[i];
        let node = &paint.styled.nodes[b.styled];
        if !b.anonymous {
            if let Some(id) = node.node_id()
                && (paint.media.frame(id).is_some()
                    || i != root && paint.doc.nodes.get(id).and_then(DeviceFrame::of).is_some())
            {
                return false;
            }
            if let Some(fx) = &node.style.effects {
                if fx.backdrop_blur > 0.0 {
                    let [bx, by, bw, bh] = b.rect;
                    if !opaque_backdrop || [bx - rx, by - ry, (rx + rw) - (bx + bw), (ry + rh) - (by + bh)]
                        .into_iter().any(|inset| inset < fx.backdrop_blur)
                    {
                        return false;
                    }
                    backdrop = true;
                }
                blur |= fx.filter_blur > 0.0;
            }
        }
        image |= matches!(b.content, Content::Image { .. });
        stack.extend(&b.children);
    }
    backdrop || (blur && image)
}

#[cfg(test)]
#[path = "frame_cache_tests.rs"]
mod tests;
