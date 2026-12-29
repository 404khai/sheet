//! The few AppKit calls Sheet makes that objc2 marks `unsafe`, behind safe functions, so the
//! app crate keeps `#![forbid(unsafe_code)]`.

#![cfg(target_os = "macos")]
#![deny(unsafe_op_in_unsafe_fn)]

mod workers;
pub use workers::*;
#[cfg(target_arch = "aarch64")]
mod rgba;
#[cfg(target_arch = "aarch64")]
pub use rgba::straight_rgba_blocks;
mod watch;
pub use watch::{FileWatch, existing_sheet_readers, process_start};
mod directories;
pub use directories::DirectoryWatch;

use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
    NSVisualEffectView, NSWindow, NSWindowOrderingMode,
};

/// Puts a behind-window `material` view under `window`'s content view, filling the window
/// and following its size, so a transparent content view draws over it. Returns the view to
/// show, hide or remove later, or `None` when the window has no content view in a frame view.
pub fn material_behind_content(window: &NSWindow, material: NSVisualEffectMaterial) -> Option<Retained<NSVisualEffectView>> {
    let content = window.contentView()?;
    // SAFETY: `superview` returns the content view's live parent (the window's frame view) or
    // nil; we hold `content` retained for the call and run on the main thread (`window` is
    // main-thread only).
    let frame_view = unsafe { content.superview() }?;
    let view = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(window.mtm()), frame_view.bounds());
    view.setMaterial(material);
    view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    view.setState(NSVisualEffectState::FollowsWindowActiveState);
    view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
    frame_view.addSubview_positioned_relativeTo(&view, NSWindowOrderingMode::Below, Some(&content));
    Some(view)
}

/// Ask macOS's allocator to return freed large allocations to the OS immediately instead of
/// holding them in deferred-reclaim caches across rapid captures.
pub fn reclaim_memory() {
    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut libc::c_void, goal: libc::size_t) -> libc::size_t;
    }
    // SAFETY: Passing a null zone asks libmalloc to relieve pressure across all zones; goal = 0
    // means "as much as possible". Safe to call from any thread.
    unsafe {
        let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}
