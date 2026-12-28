//! Live shaders for a window: one thread with its own GPU device draws every shader the view
//! shows, about 30 times a second while any of them moves, into shared [`rune::Pixels`] the
//! view draws from. Setting pixels wakes the window, so the view never polls.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use rune::Pixels;

use crate::{Params, Renderer, Shader};
use crate::gpu::Draw;

const FRAME: Duration = Duration::from_millis(33);
const RETRY: Duration = Duration::from_millis(250);

/// Node IDs are authored strings and may include any gallery name or prefix.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum JobKey {
    Node(String),
    Gallery(&'static str),
}

/// Keep both lookups allocation-free while painting.
#[derive(Clone, Default)]
pub struct Frames {
    pub nodes: HashMap<String, Pixels>,
    pub gallery: HashMap<&'static str, Pixels>,
}

impl Frames {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.gallery.is_empty()
    }

    fn for_slots(slots: &[Slot]) -> Self {
        let tiles = slots
            .iter()
            .filter(|s| matches!(s.job.key, JobKey::Gallery(_)))
            .count();
        let mut frames = Frames {
            nodes: HashMap::with_capacity(slots.len() - tiles),
            gallery: HashMap::with_capacity(tiles),
        };
        for slot in slots {
            match &slot.job.key {
                JobKey::Node(id) => {
                    frames.nodes.insert(id.clone(), slot.pixels.clone());
                }
                JobKey::Gallery(name) => {
                    frames.gallery.insert(name, slot.pixels.clone());
                }
            }
        }
        frames
    }
}

/// One shader box the view shows.
#[derive(Clone, Debug)]
pub struct Job {
    /// Stable per box (a node id, or a gallery slot).
    pub key: JobKey,
    pub shader: &'static Shader,
    pub params: Params,
    /// CSS px.
    pub size: (f32, f32),
    /// Device pixels per px.
    pub scale: f32,
    /// The loaded picture `params` name, for a shader that takes one.
    pub picture: Option<Pixels>,
    /// Draw one still frame even if the shader moves (thumbnails).
    pub still: bool,
}

impl Job {
    fn same_frame(&self, other: &Job) -> bool {
        std::ptr::eq(self.shader, other.shader)
            && self.params == other.params
            && self.size == other.size
            && self.scale == other.scale
            && self.picture.as_ref().map(Pixels::signature) == other.picture.as_ref().map(Pixels::signature)
    }

    fn animated(&self) -> bool {
        !self.still && self.shader.animates(&self.params)
    }
}

struct Slot {
    job: Job,
    pixels: Pixels,
    animated: bool,
    drawn: AtomicBool,
}

#[cfg(test)]
#[derive(Clone, Default)]
pub(super) struct Probe {
    pub attempts: usize,
    pub renderer: std::sync::Weak<()>,
    fail_next: bool,
}

#[derive(Default)]
struct State {
    #[cfg(test)]
    probe: Probe,
    jobs: Arc<[Slot]>,
    running: bool,
    stopped: bool,
    window_visible: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    check_window: bool,
    live_hidden: bool,
}

type Shared = Arc<(Mutex<State>, Condvar)>;

/// Allocate a device and a thread only while a screen has shader jobs.
#[derive(Clone)]
pub struct Player(Arc<Owner>);

#[derive(Default)]
struct Owner {
    shared: Shared,
}

impl Drop for Owner {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.0.lock() {
            state.stopped = true;
        }
        self.shared.1.notify_one();
    }
}

impl Default for Player {
    fn default() -> Self {
        Self::spawn()
    }
}

impl Player {
    pub fn spawn() -> Player {
        Player(Arc::default())
    }

    /// The desktop renderer can stop polling when minimized, but this player
    /// owns an independent device. Check visibility from its worker as well.
    pub fn observe_window(&self, visible: impl Fn() -> bool + Send + Sync + 'static) {
        if let Ok(mut state) = self.0.shared.0.lock() {
            state.window_visible = Some(Arc::new(visible));
            state.check_window = true;
        }
        self.0.shared.1.notify_one();
    }

    /// Rune reports compositor occlusion even when the native window has no
    /// minimized flag (notably on Wayland). Only a restore can clear this signal.
    pub fn set_live_visibility(&self, visible: bool) {
        if let Ok(mut state) = self.0.shared.0.lock() {
            state.live_hidden = !visible;
            state.check_window = true;
        }
        self.0.shared.1.notify_one();
    }

    /// A focus change is a hint to check immediately. An unfocused window
    /// can still be visible and should continue playing.
    pub fn refresh_visibility(&self) {
        if let Ok(mut state) = self.0.shared.0.lock() {
            state.check_window = true;
        }
        self.0.shared.1.notify_one();
    }

    /// Preserve pixel handles across plan changes. A still image need only be
    /// rendered again when an input changed or the last draw never finished.
    pub fn set_jobs(&self, mut jobs: Vec<Job>) -> Frames {
        // A CPU-only window has no live previews. Clear any previous plan without
        // starting a worker that would retry device creation indefinitely.
        if !jobs.is_empty() && crate::gpu::cpu_only() {
            jobs.clear();
        }
        let shared = &self.0.shared;
        let (lock, cvar) = &**shared;
        let Ok(mut state) = lock.lock() else {
            return Frames::default();
        };
        if jobs.is_empty() && state.jobs.is_empty() {
            return Frames::default();
        }
        // A document edit can replace a layout without touching any shaders.
        // Keep the worker drawing its current frame across such edits.
        if state.running
            && jobs.len() == state.jobs.len()
            && jobs.iter().zip(&*state.jobs).all(|(job, slot)| {
                job.key == slot.job.key && job.still == slot.job.still && job.same_frame(&slot.job)
            })
        {
            return Frames::for_slots(&state.jobs);
        }
        let old: HashMap<_, _> = state
            .jobs
            .iter()
            .map(|slot| (&slot.job.key, slot))
            .collect();
        let next: Arc<[Slot]> = jobs
            .into_iter()
            .map(|job| {
                let prior = old.get(&job.key);
                let pixels = prior.map(|s| s.pixels.clone()).unwrap_or_default();
                let ready = prior
                    .is_some_and(|s| s.drawn.load(Ordering::Acquire) && s.job.same_frame(&job));
                Slot {
                    animated: job.animated(),
                    job,
                    pixels,
                    drawn: AtomicBool::new(ready),
                }
            })
            .collect();
        let out = Frames::for_slots(&next);
        let previous = std::mem::replace(&mut state.jobs, next);
        if !state.running && needs_frame(&state.jobs) {
            let worker = shared.clone();
            match std::thread::Builder::new()
                .name("sheet-shaders".into())
                .spawn(move || run(worker))
            {
                Ok(_) => state.running = true,
                Err(e) => eprintln!("[sheet] could not start the shader player: {e}"),
            }
        }
        drop(state);
        cvar.notify_one();
        drop(previous);
        out
    }

    #[cfg(test)]
    pub(super) fn probe(&self) -> (bool, Probe) {
        let state = self.0.shared.0.lock().expect("player state");
        (state.running, state.probe.clone())
    }

    #[cfg(test)]
    pub(super) fn fail_next_gpu_start(&self) {
        self.0
            .shared
            .0
            .lock()
            .expect("player state")
            .probe
            .fail_next = true;
    }
}

fn needs_frame(jobs: &[Slot]) -> bool {
    jobs.iter()
        .any(|slot| slot.animated || !slot.drawn.load(Ordering::Acquire))
}

fn create_renderer(_shared: &Shared) -> Result<Renderer, String> {
    #[cfg(test)]
    {
        let mut state = _shared.0.lock().expect("player state");
        state.probe.attempts += 1;
        if std::mem::take(&mut state.probe.fail_next) {
            return Err("simulated device loss".into());
        }
    }
    let renderer = Renderer::new(&crate::gpu::offscreen_gpu()?);
    #[cfg(test)]
    {
        _shared.0.lock().expect("player state").probe.renderer = Arc::downgrade(&renderer.lifetime);
    }
    Ok(renderer)
}

fn run(shared: Shared) {
    #[cfg(target_os = "macos")]
    sheet_appkit::set_worker_qos(true);
    let (lock, cvar) = &*shared;
    let start = Instant::now();
    let mut check_at = start;
    let mut renderer = None;
    let mut retry = RETRY;
    let Ok(mut state) = lock.lock() else { return };
    loop {
        if state.stopped
            || state.jobs.is_empty()
            || (renderer.is_none() && !needs_frame(&state.jobs))
        {
            state.running = false;
            return;
        }
        // X11 can need a server round trip. Keep it off the UI thread and
        // outside the jobs lock, and don't ask on every draw.
        let visibility = if state.check_window || Instant::now() >= check_at {
            state.check_window = false;
            check_at = Instant::now() + Duration::from_millis(150);
            state.window_visible.clone()
        } else {
            None
        };
        let live_hidden = state.live_hidden;
        let jobs = state.jobs.clone();
        drop(state);

        if live_hidden || visibility.is_some_and(|visible| !visible()) {
            // Retain the pixels, release the device and textures outside the
            // lock. A native-only minimize can restore without a focus event.
            renderer = None;
            retry = RETRY;
            drop(jobs);
            let Ok(current) = lock.lock() else { return };
            state = if live_hidden {
                let Ok(s) = cvar.wait_while(current, |s| {
                    !s.stopped && !s.jobs.is_empty() && s.live_hidden
                }) else {
                    return;
                };
                s
            } else {
                let Ok((s, _)) = cvar.wait_timeout_while(current, Duration::from_secs(1), |s| {
                    !s.stopped && !s.jobs.is_empty() && !s.check_window
                }) else {
                    return;
                };
                s
            };
            check_at = Instant::now();
            continue;
        }
        let renderer = match renderer {
            Some(ref mut renderer) => renderer,
            None => match create_renderer(&shared) {
                Ok(device) => {
                    retry = RETRY;
                    renderer.insert(device)
                }
                Err(e) => {
                    if retry == RETRY {
                        eprintln!("[sheet] shader GPU unavailable, retrying: {e}");
                    }
                    drop(jobs);
                    let Ok(current) = lock.lock() else { return };
                    let Ok((s, _)) = cvar.wait_timeout_while(current, retry, |s| {
                        !s.stopped && !s.live_hidden && !s.check_window && needs_frame(&s.jobs)
                    }) else {
                        return;
                    };
                    state = s;
                    check_at = Instant::now();
                    retry = (retry * 2).min(Duration::from_secs(4));
                    continue;
                }
            },
        };
        let frame_start = Instant::now();
        let t = start.elapsed().as_secs_f32() + crate::STILL_SECONDS;
        let moving = jobs.iter().any(|slot| slot.animated);
        let mut active = jobs.iter().filter(|slot| slot.animated || !slot.drawn.load(Ordering::Acquire));
        let draws: Vec<_> = active.clone().map(|slot| {
            let job = &slot.job;
            let at = if slot.animated { t } else { crate::STILL_SECONDS };
            Draw::new(job.shader, &job.params, job.size, job.scale, at).with_picture(job.picture.as_ref())
        }).collect();
        let mut offset = 0;
        while offset < draws.len() {
            let rendered = renderer.submit(&draws[offset..]);
            offset += rendered.len();
            // A new plan can arrive during a draw. Don't spend the remainder
            // of this frame rendering a gallery the user already closed.
            let Ok(current) = lock.lock() else { return };
            if current.stopped || current.live_hidden || !Arc::ptr_eq(&current.jobs, &jobs) {
                break;
            }
            drop(current);
            for (result, slot) in rendered.zip(&mut active) {
                match result {
                    Ok(f) => {
                        slot.pixels.set(f.width, f.height, f.rgba);
                        slot.drawn.store(true, Ordering::Release);
                    }
                    Err(e) => eprintln!("[sheet] {e}"),
                }
            }
        }
        let Ok(current) = lock.lock() else { return };
        let unchanged =
            |s: &mut State| !s.stopped && !s.check_window && Arc::ptr_eq(&s.jobs, &jobs);
        state = if moving {
            let rest = FRAME.saturating_sub(frame_start.elapsed());
            let Ok((s, _)) = cvar.wait_timeout_while(current, rest, unchanged) else {
                return;
            };
            s
        } else {
            // Let a short burst of edits share a device, then release it.
            // The already drawn pixels live with the slots.
            let Ok((mut s, timeout)) =
                cvar.wait_timeout_while(current, Duration::from_secs(2), unchanged)
            else {
                return;
            };
            if timeout.timed_out() && unchanged(&mut s) {
                s.running = false;
                return;
            }
            s
        };
    }
}
