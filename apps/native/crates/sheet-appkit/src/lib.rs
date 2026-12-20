//! The few AppKit calls Sheet makes that objc2 marks `unsafe`, behind safe functions, so the
//! app crate keeps `#![forbid(unsafe_code)]`.

#![cfg(target_os = "macos")]
#![deny(unsafe_op_in_unsafe_fn)]

mod workers;
pub use workers::*;
mod watch;
pub use watch::{FileWatch, existing_sheet_readers, process_start};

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
