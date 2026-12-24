use std::time::Duration;
use rune::time::Instant;

#[cfg(target_os = "macos")]
use objc2::{MainThreadMarker, rc::Retained};
#[cfg(target_os = "macos")]
use objc2_app_kit::{NSApplication, NSColor, NSHapticFeedbackPattern, NSWindow};

const TICK_DISTANCE: f64 = 24.0;
const TICK_INTERVAL: Duration = Duration::from_millis(60);

type Size = (f64, f64);

#[derive(Default)]
struct ResizeFeedback {
    size: Option<Size>,
    last_tick: Option<(Size, Instant)>,
}

impl ResizeFeedback {
    fn should_tick(&mut self, size: Size, live_resize: bool, now: Instant) -> bool {
        let previous = self.size.replace(size);
        if !live_resize {
            self.last_tick = None;
            return false;
        }
        if previous.is_none() || previous == Some(size) {
            return false;
        }
        if let Some(((width, height), at)) = self.last_tick {
            let distance = (size.0 - width).abs().max((size.1 - height).abs());
            if distance < TICK_DISTANCE || now.duration_since(at) < TICK_INTERVAL {
                return false;
            }
        }
        self.last_tick = Some((size, now));
        true
    }
}

#[cfg(target_os = "macos")]
fn ns_window(handle: &rune::WindowHandle) -> Option<Retained<NSWindow>> {
    let number = handle.window_number()?;
    let main_thread = MainThreadMarker::new()?;
    NSApplication::sharedApplication(main_thread).windowWithWindowNumber(number as isize)
}

/// Use AppKit's standard rounded-rect shadow instead of alpha-masked compositing
/// without changing the nonopaque Metal layer or the live vibrancy underneath it.
#[cfg(target_os = "macos")]
fn use_standard_window_shadow(handle: &rune::WindowHandle) {
    if let Some(window) = ns_window(handle) {
        window.setOpaque(true);
        window.setBackgroundColor(Some(&NSColor::windowBackgroundColor()));
        window.invalidateShadow();
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn install(app: rune::App<crate::App>) -> rune::App<crate::App> {
    use std::{cell::OnceCell, rc::Rc};

    // Rune refreshes this handle if it recreates the native window.
    let window = Rc::new(OnceCell::<rune::WindowHandle>::new());
    let created_window = Rc::clone(&window);
    let mut feedback = ResizeFeedback::default();
    let mut last_press = None;
    let app = app.on_ready(use_standard_window_shadow);
    app.on_window(move |handle| {
        created_window.get_or_init(|| handle.clone());
    })
    // Rune draws synchronously during AppKit's window resize, including on the CPU renderer.
    .on_frame_drawn(move |rt| {
        let Some(window) = window.get().and_then(ns_window) else {
            return;
        };
        let size = window.frame().size;
        let resized = feedback.should_tick(
            (size.width, size.height),
            window.inLiveResize(),
            Instant::now(),
        );
        // Each input frame has one timestamp, even for overlapping controls.
        // Discard stale presses if the window stopped drawing in the meantime.
        let pressed = rt.state.last_press_haptic.is_some_and(|at| {
            last_press.replace(at) != Some(at) && rt.clock() - at < 0.1
        });
        if resized || pressed {
            crate::widgets::play(NSHapticFeedbackPattern::LevelChange);
        }
    })
}
