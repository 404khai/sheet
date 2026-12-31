use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{Arc, mpsc};

use rune::{Color, Pixels};
use sheet_css::{ComputedStyle, StyledTree, paint::Blend, style::Overflow};
use sheet_layout::{Content, Layout};
use sheet_model::{Document, frames::DeviceFrame};
use sheet_render::{Images, Paint};

pub(crate) const PIXEL_BUDGET: usize = 16 * 1024 * 1024;
const ENTRY_LIMIT: usize = 48;
const QUEUE_LIMIT: usize = 24;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FrameKey {
    pub design: String,
    pub page: Option<String>,
    pub frame: String,
    pub canvas_gen: u64,
    pub frame_gen: u64,
    pub dark: bool,
    /// The canvas color behind the frame, which its backdrop blurs pick up.
    pub stage: Color,
}

impl FrameKey {
    /// Whether both name one frame, whatever version of it.
    fn same_frame(&self, other: &Self) -> bool {
        (&self.design, &self.page, &self.frame) == (&other.design, &other.page, &other.frame)
    }
}

#[derive(Clone, Debug, PartialEq)]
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
                    key.frame.stage, rune::Env::new(key.frame.dark, f32::from_bits(key.scale)),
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

    /// Rasters asked for that have not arrived.
    pub fn pending(&self) -> usize {
        self.state.borrow().pending.len()
    }

    /// The newest raster of a frame, whatever version of it: what to show until its next one.
    pub fn latest(&self, frame: &FrameKey) -> Option<Pixels> {
        self.state.borrow().rasters.iter().rev()
            .find(|(key, pixels)| key.frame.same_frame(frame) && key.frame.dark == frame.dark && pixels.is_some())
            .and_then(|(_, pixels)| pixels.clone())
    }

    /// Waits for everything asked for. Captures have no window for a raster to wake.
    pub fn finish(&mut self) -> bool {
        let began = rune::time::Instant::now();
        let mut changed = false;
        while self.pending() > 0 && began.elapsed().as_secs() < 20 {
            if self.poll() { changed = true } else { std::thread::sleep(std::time::Duration::from_millis(2)) }
        }
        changed
    }

    pub fn get(&self, frame: &FrameKey, scale: f32) -> Option<Pixels> {
        let mut state = self.state.borrow_mut();
        // A tier that failed is found here too, so the frame draws live instead of blurred.
        let exact = state.rasters.iter().rposition(|(key, _)| &key.frame == frame && key.scale == scale.to_bits());
        let index = exact.or_else(|| state.rasters.iter().rposition(|(key, pixels)| &key.frame == frame && pixels.is_some()))?;
        let entry = state.rasters.remove(index)?;
        let pixels = entry.1.clone();
        state.rasters.push_back(entry);
        pixels
    }

    pub fn request(&self, frame: FrameKey, scale: f32, root: usize, source: impl FnOnce() -> Source) {
        let Some(wake) = &self.wake else { return };
        let mut state = self.state.borrow_mut();
        let key = Key { frame, scale: scale.to_bits() };
        // One raster at a time per frame: the redraw after it asks for the version shown then.
        if state.pending.iter().any(|pending| pending.frame.same_frame(&key.frame)) || state.rasters.iter().any(|entry| entry.0 == key) {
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
            let frame = &result.0.frame;
            state.rasters.retain(|(key, pixels)| {
                let keep = &key.frame == frame || !key.frame.same_frame(frame);
                if !keep { state.pixels -= pixel_count(pixels); }
                keep
            });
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

/// The scale a frame is rastered at for `zoom`, or `None` when it is too close for a raster
/// to look sharp.
pub(crate) fn zoom_tier(zoom: f32) -> Option<f32> {
    [0.5, 1.0, 2.0, 4.0].into_iter().find(|tier| zoom <= tier * 1.25)
}

pub(crate) fn raster_size([_, _, w, h]: [f32; 4], scale: f32) -> Option<usize> {
    let (w, h) = ((w * scale).ceil(), (h * scale).ceil());
    ((1.0..=4096.0).contains(&w) && (1.0..=4096.0).contains(&h) && w * h <= 4_194_304.0)
        .then_some((w * h) as usize)
}

pub(crate) fn clips(style: &ComputedStyle) -> bool {
    style.overflow_x != Overflow::Visible || style.overflow_y != Overflow::Visible
}

pub(crate) fn holds_live_shader(paint: &Paint<'_>, root: usize) -> bool {
    let b = &paint.layout.boxes[root];
    let node = &paint.styled.nodes[b.styled];
    (!b.anonymous && sheet_shaders::read(&node.attributes)
        .is_some_and(|(shader, params)| shader.animates(&params)))
        || b.children.iter().any(|&child| holds_live_shader(paint, child))
}

/// Rune's layer cache isolates the subtree from previously painted siblings.
/// A backdrop filter or a lens must keep sampling those siblings as they move.
/// Check the actual paint once on a frame memo miss, including sharp lenses
/// whose blur radius is zero.
pub(crate) fn cache_if_independent(frame: rune::El) -> rune::El {
    fn reads_backdrop(el: &rune::El) -> bool {
        el.vis.cold.rare_extra_get().is_some_and(|fx| {
            fx.backdrop_blur > 0. || fx.effect.is_some_and(|slot| slot.backdrop)
        }) || el.children.iter().any(reads_backdrop)
    }

    if reads_backdrop(&frame) { frame } else { frame.cache() }
}

/// Whether glass at `rect` visibly picks up a frame painted before `root`. Past 2.5σ a blur
/// carries under 1% of what it samples.
fn shows_neighbor(paint: &Paint<'_>, root: usize, [x, y, w, h]: [f32; 4], blur: f32) -> bool {
    let reach = 2.5 * blur;
    paint.roots().iter().take_while(|&&other| other != root).any(|&other| {
        let [left, top, right, bottom] = paint.layout.boxes[other].paint_bounds;
        left < x + w + reach && right > x - reach && top < y + h + reach && bottom > y - reach
    })
}

pub(crate) fn eligible(paint: &Paint<'_>, root: usize) -> bool {
    let b = &paint.layout.boxes[root];
    let style = &paint.styled.nodes[b.styled].style;
    let blends = |style: &ComputedStyle| style.effects.as_deref().is_some_and(|fx| fx.blend != Blend::Normal);
    // A root backdrop is painted before its own fill, unlike a descendant's backdrop.
    if !style.transforms().is_empty() || style.has_backdrop() || blends(style) {
        return false;
    }
    let [rx, ry, rw, rh] = b.rect;
    let opaque_backdrop = clips(style) && style.background_color.a >= 0.999 && style.opacity >= 0.999
        && sheet_render::paint::color_fills_box(style, b.padding)
        && style.radius.iter().flatten().all(|r| r.fixed() == Some(0.0));
    let (mut backdrop, mut blur, mut image) = (false, false, false);
    let mut stack = vec![(root, false)];
    while let Some((i, mut moved)) = stack.pop() {
        let b = &paint.layout.boxes[i];
        let node = &paint.styled.nodes[b.styled];
        if !b.anonymous {
            if let Some(id) = node.node_id()
                && (paint.media.frame(id).is_some()
                    || i != root && paint.doc.nodes.get(id).and_then(DeviceFrame::of).is_some())
            {
                return false;
            }
            // Without an opaque root, a blended layer mixes with the canvas behind the frame.
            if blends(&node.style) && !opaque_backdrop {
                return false;
            }
            moved |= !node.style.transforms().is_empty();
            if let Some(fx) = &node.style.effects {
                // Materials sample live content, including a layer being dragged.
                if fx.material.is_some() { return false; }
                if !fx.backdrop_filter.is_empty() {
                    let sigma = fx.backdrop_blurs().sum::<f32>();
                    let [bx, by, bw, bh] = b.rect;
                    if moved || !opaque_backdrop || [bx - rx, by - ry, (rx + rw) - (bx + bw), (ry + rh) - (by + bh)]
                        .into_iter().any(|inset| inset < sigma)
                        || shows_neighbor(paint, root, b.rect, sigma)
                    {
                        return false;
                    }
                    backdrop = true;
                }
                blur |= fx.filter_blur() > 0.0;
            }
        }
        image |= matches!(b.content, Content::Image { .. });
        stack.extend(b.children.iter().map(|&child| (child, moved)));
    }
    backdrop || (blur && image)
}

/// The words a frame shows, one text box per line, for the screen readers its raster hides
/// them from. Text cut off by a limit is read whole.
pub(crate) fn frame_text(styled: &StyledTree, layout: &Layout, root: usize) -> String {
    let mut lines = Vec::new();
    let mut stack = vec![root];
    while let Some(i) = stack.pop() {
        let b = &layout.boxes[i];
        let style = &styled.nodes[b.styled].style;
        if !b.anonymous && (!style.visible || style.opacity <= 0.001) { continue; }
        if let Content::Text(run) | Content::Field(run) = &b.content
            && !run.is_blank()
        {
            lines.push(run.text.trim());
        }
        stack.extend(b.children.iter().rev());
    }
    lines.join("\n")
}

#[cfg(test)]
#[path = "frame_cache_tests.rs"]
mod tests;
