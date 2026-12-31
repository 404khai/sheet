//! Getting around a design: the frame scrubber in the canvas corner with its preview and radar,
//! the frame grid it opens, and the page picker in the path.
//!
//! All of it is view state. Peeking moves nothing, going somewhere moves the camera and the
//! selection, and none of it writes to the document.

mod geometry;
mod grid;
mod index;
mod pages;
mod preview;
mod radar;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod scenes;
mod scrubber;
mod sketch;
mod thumbnails;

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::Duration;

use rune::{Color, El, TextEdit, Tx};
use sheet_model::NodeId;

use crate::App;
use crate::editor::Editor;
use crate::frame_cache::FrameCache;
use crate::theme::Theme;

pub(crate) use geometry::{Canvas, Dock, HEIGHT};
pub(crate) use pages::PAGES;
#[cfg(target_os = "macos")]
pub(crate) use pages::{segment, segment_width};
#[cfg(not(target_os = "macos"))]
pub(crate) use pages::titlebar_button;
pub(crate) use scrubber::{corner, dock};
pub(crate) use thumbnails::Thumbnails;

/// How long the preview outlives the pointer, which is enough to reach it from a tick.
const LINGER: Duration = Duration::from_millis(155);

/// The one popover that is open.
pub(crate) enum Popover {
    Frames { search: TextEdit, filter: Filter },
    Pages,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Filter {
    #[default]
    All,
    Comments,
    Agents,
}

/// What the pointer or focus is on that keeps the preview open. The preview closes once it is
/// on none of them.
#[derive(Clone, Copy)]
enum Hold {
    Ticks = 1,
    Previous = 2,
    Next = 4,
    Card = 8,
    Focus = 16,
}

/// The run of ticks on screen.
#[derive(Clone, Copy, Default, PartialEq)]
struct Window {
    start: usize,
    shown: usize,
    total: usize,
    current: Option<usize>,
}

pub(crate) struct FrameNav {
    /// The frame in the preview, by id: an edit can move its place in the row.
    peek: Option<NodeId>,
    /// Keeps the preview open wherever the pointer goes.
    pinned: bool,
    /// The tick under the pointer or keyboard focus, drawn tall.
    hot: Option<NodeId>,
    held: u8,
    /// When the preview closes after keyboard focus left it.
    leave_at: Option<f64>,
    open: Option<Popover>,
    window: Cell<Window>,
    /// Wheel travel over the ticks that has not amounted to a step.
    wheel: f32,
    /// Where Live's navigation went when it is not an entered playable frame (a static frame or overview).
    live: Option<Option<NodeId>>,
    index: RefCell<Option<(index::Key, Arc<index::FrameIndex>)>>,
    comments_gen: u64,
    /// Previewed artwork, apart from the canvas's own rasters and their scales.
    pub(crate) peeks: FrameCache,
    pub(crate) pages: Thumbnails,
    /// Redrawn alone while the camera moves.
    radar: rune::RetainedRegion,
    /// How much of the canvas's right and bottom the controls cover.
    covered: Cell<[f32; 2]>,
    /// Fit is drawn as being where the camera is, which the next pan ends.
    at_overview: Cell<bool>,
    /// Artwork can be rasterized here. The preview goes without a picture otherwise.
    rasters: bool,
}

impl Default for FrameNav {
    fn default() -> Self {
        Self {
            peek: None,
            pinned: false,
            hot: None,
            held: 0,
            leave_at: None,
            open: None,
            window: Default::default(),
            wheel: 0.,
            live: None,
            index: Default::default(),
            comments_gen: 0,
            peeks: Default::default(),
            pages: Default::default(),
            radar: rune::RetainedRegion::new(),
            covered: Default::default(),
            at_overview: Default::default(),
            rasters: cfg!(not(target_arch = "wasm32")),
        }
    }
}

impl FrameNav {
    /// Lets artwork be drawn on other threads, which `wake` reports back from.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn connect(&mut self, wake: &Arc<dyn Fn() + Send + Sync>) {
        self.peeks.connect(wake.clone());
        self.pages.connect(wake.clone());
    }

    /// Shows a frame in the preview because the pointer or focus is on its control.
    fn show(&mut self, id: &str) {
        if self.open.is_some() { return; }
        self.peek = Some(id.to_owned());
        self.leave_at = None;
    }

    fn hold(&mut self, by: Hold, on: bool) {
        if on {
            self.held |= by as u8;
            self.leave_at = None;
        } else {
            self.held &= !(by as u8);
            self.settle();
        }
    }

    /// Focus says nothing about where it goes next, so the preview waits as it does for a pointer.
    fn focus(&mut self, on: bool, tx: &mut Tx) {
        if on { return self.hold(Hold::Focus, true); }
        self.held &= !(Hold::Focus as u8);
        self.leave_at = Some(tx.clock() + LINGER.as_secs_f64());
        tx.wake_after(LINGER);
    }

    fn settle(&mut self) {
        if self.held == 0 && self.leave_at.is_none() {
            self.hot = None;
            if !self.pinned { self.peek = None; }
        }
    }

    /// Closes the preview, pinned or not.
    pub(crate) fn dismiss(&mut self) {
        self.peek = None;
        self.pinned = false;
        self.hot = None;
        self.held = 0;
        self.leave_at = None;
    }

    pub(crate) fn previewing(&self) -> bool {
        self.peek.is_some()
    }

    pub(crate) fn popover_open(&self) -> bool {
        self.open.is_some()
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn picking_page(&self) -> bool {
        matches!(self.open, Some(Popover::Pages))
    }

    /// How much of the canvas's right and bottom the controls cover.
    pub(crate) fn covered(&self) -> [f32; 2] {
        self.covered.get()
    }

    pub(crate) fn close(&mut self) {
        self.open = None;
    }

    /// Explicit Live frame entry hands tracking back to the entered prototype frame.
    pub(crate) fn clear_live(&mut self) {
        self.live = None;
    }

    pub(crate) fn set_live_overview(&mut self) {
        self.live = Some(None);
    }

    fn open(&mut self, popover: Popover) {
        // A pinned preview comes back when the popover closes.
        if !self.pinned { self.dismiss(); }
        self.hot = None;
        self.held = 0;
        self.open = Some(popover);
    }

    pub(crate) fn comments_changed(&mut self) {
        self.comments_gen += 1;
    }

    /// Another page, or none: nothing here belongs to it.
    pub(crate) fn leave_page(&mut self) {
        self.dismiss();
        self.close();
        self.window.take();
        self.wheel = 0.;
        self.live = None;
        self.peeks.clear();
    }

    pub(crate) fn park(&mut self) {
        self.leave_page();
        self.index.take();
        self.pages.clear();
    }

    /// The first tick to show. The row follows the current frame, but holds still under the
    /// pointer while that frame is on it.
    fn first_tick(&self, shown: usize, total: usize, current: Option<usize>) -> usize {
        let was = self.window.get();
        let mut start = was.start;
        if (was.shown, was.total, was.current) != (shown, total, current) {
            let visible = was.shown == shown && current.is_some_and(|i| (start..start + shown).contains(&i));
            if self.hot.is_none() || !visible {
                start = current.unwrap_or(0).saturating_sub(shown / 2);
            }
        }
        start = start.min(total.saturating_sub(shown));
        self.window.set(Window { start, shown, total, current });
        start
    }

    /// Moves the row of ticks, and only that. Returns whether it had anywhere to go.
    fn scroll_ticks(&mut self, delta: f32, notched: bool) -> bool {
        /// A trackpad sends many small moves; this much is one step.
        const STEP: f32 = 14.;
        if self.wheel * delta < 0. { self.wheel = 0.; }
        self.wheel += delta;
        if delta == 0. || !notched && self.wheel.abs() < STEP { return false; }
        self.wheel = 0.;
        let mut window = self.window.get();
        let by = (window.shown / 3).max(1);
        let last = window.total.saturating_sub(window.shown);
        // Content moving up or left brings later frames.
        let start = if delta < 0. { (window.start + by).min(last) } else { window.start.saturating_sub(by) };
        let moved = start != window.start;
        window.start = start;
        self.window.set(window);
        moved
    }

    /// Moves the radar's viewport when nothing else has to be drawn again. Returns whether there
    /// is a radar on screen to do it for.
    pub(crate) fn redraw_radar(&self, tx: &mut Tx) -> bool {
        let Some(radar) = self.radar.mount_token() else { return false };
        tx.retained_only(radar);
        true
    }
}

impl Editor {
    /// Whether Fit is drawn as current and the camera has since moved, which takes a new view.
    pub(crate) fn left_overview(&self) -> bool {
        self.nav.at_overview.get() && !self.shows_overview()
    }

    /// Whether the page has frames to move between and the editor is there to do it.
    pub(crate) fn frames_shown(&self) -> bool {
        !self.presenting() && self.frame_index().len() > 1
    }

    /// Goes to a top-level frame. In Design it is selected; Live keeps running and enters it.
    pub(crate) fn go_to_frame(&mut self, id: NodeId, tx: &mut Tx) {
        if self.presenting() || self.frame_index().position(&id).is_none() { return; }
        if self.live_canvas {
            if self.playable_root(&id) {
                self.activate_inline(id.clone(), tx);
            } else {
                self.clear_inline_focus(tx);
                self.nav.live = Some(Some(id.clone()));
            }
        } else {
            // A top-level frame has no layer ancestors to unfold.
            self.select(Some(id.clone()));
        }
        self.arrive_at(id);
    }

    /// The frame is current. A pinned preview goes along, and the camera sets off.
    pub(crate) fn arrive_at(&mut self, id: NodeId) {
        if self.nav.pinned { self.nav.peek = Some(id.clone()); }
        self.fly_to_frame(id);
    }

    /// The next or previous top-level frame, wrapping.
    pub(crate) fn step_frame(&mut self, previous: bool, tx: &mut Tx) {
        if !self.live_canvas { return self.cycle_frame(previous); }
        if let Some(id) = self.frame_beside(previous) { self.go_to_frame(id, tx); }
    }

    /// Pulls back to the whole page, with no frame picked out.
    pub(crate) fn go_to_overview(&mut self, tx: &mut Tx) {
        if self.presenting() { return; }
        if self.live_canvas {
            self.clear_inline_focus(tx);
            self.nav.live = Some(None);
        } else if self.selected.is_some() {
            self.select(None);
        }
        self.fly_to_overview();
    }

    /// Runs once a frame: what arrived, what is over, and what no longer exists.
    pub(crate) fn step_navigation(&mut self, clock: f64, headless: bool, tx: &mut Tx) -> bool {
        let mut changed = self.nav.peeks.poll();
        // A capture has no later frame for the artwork to turn up in.
        if headless { changed |= self.nav.peeks.finish(); }
        changed |= self.step_thumbnails(headless, tx);
        if let Some(at) = self.nav.leave_at {
            if clock < at {
                tx.wake_at(at);
            } else {
                self.nav.leave_at = None;
                self.nav.settle();
                changed = true;
            }
        }
        if !self.live_canvas { self.nav.live = None; }
        if !self.nav.previewing() && self.nav.open.is_none() { return changed; }
        let shown = self.frames_shown();
        if self.nav.previewing() {
            let exists = self.nav.peek.as_ref().is_some_and(|id| self.frame_index().position(id).is_some());
            if !shown || !exists {
                self.nav.dismiss();
                changed = true;
            }
        }
        let gone = match self.nav.open {
            Some(Popover::Frames { .. }) => !shown,
            Some(Popover::Pages) => self.presenting(),
            None => false,
        };
        if gone {
            self.nav.close();
            changed = true;
        }
        changed
    }
}

/// Goes to a frame from one of the navigator's controls.
fn visit(s: &mut App, id: &str, tx: &mut Tx) {
    s.with_editor(|ed, db| {
        ed.commit_canvas_text(db);
        ed.nav.close();
        ed.go_to_frame(id.to_owned(), tx);
    });
}

fn visit_overview(s: &mut App, tx: &mut Tx) {
    s.with_editor(|ed, db| {
        ed.commit_canvas_text(db);
        ed.nav.close();
        ed.go_to_overview(tx);
    });
}

/// Closes the open popover and puts focus back on what opened it.
pub(crate) fn dismiss_popover(s: &mut App, tx: &mut Tx) -> bool {
    let Some(ed) = s.editor_mut() else { return false };
    let trigger = match ed.nav.open.take() {
        Some(Popover::Frames { .. }) => scrubber::COUNT,
        Some(Popover::Pages) => PAGES,
        None => return false,
    };
    tx.focus(trigger, tx.by_keys());
    true
}

/// The open popover, over the whole window.
pub(crate) fn popover(t: &Theme, ed: &Editor, canvas: &Canvas, dock: &Dock) -> Option<El> {
    match ed.nav.open.as_ref()? {
        Popover::Frames { search, filter } => grid::view(t, ed, search, *filter, canvas, dock),
        Popover::Pages => Some(pages::view(t, ed)),
    }
}

/// A sparkle where an agent works, and a dot or count where people wait for an answer.
fn agent_mark(t: &Theme, size: f32) -> El {
    crate::icons::icon("sparkles", size, t.component)
}

fn comment_count(t: &Theme, count: usize, size: f32, ink: Color) -> El {
    rune::row().gap(3.).items_center()
        .child(crate::icons::icon("comment", size, t.selection))
        .child(crate::widgets::label(count.to_string(), rune::TextStyle { size: 10.5, ..crate::theme::ty::XS }.features("'tnum' 1"), ink))
}

/// `Frame 3: Checkout, 2 comments, agent active`, for a screen reader.
fn spoken(number: usize, name: &str, comments: usize, agent: bool) -> String {
    let mut text = tr!("Frame {{0}}: {{1}}", number, name);
    if comments > 0 { text = format!("{text}, {}", comments_text(comments)); }
    if agent { text = format!("{text}, {}", tr!("Agent active")); }
    text
}

fn comments_text(count: usize) -> String {
    if count == 1 { tr!("1 comment").to_owned() } else { tr!("{{0}} comments", count) }
}

#[cfg(test)]
mod tests;
