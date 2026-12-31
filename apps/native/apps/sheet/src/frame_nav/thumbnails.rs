//! Pictures of whole pages for the page picker, drawn one at a time away from the UI thread.
//! The picker asks for the ones it shows, and each that arrives asks for the next.

use std::cell::RefCell;
use std::sync::{Arc, Weak, mpsc};
use std::time::Duration;

use rune::{Pixels, Tx};
use sheet_model::{Document, PageId};

use crate::editor::Editor;

type Wake = Arc<dyn Fn() + Send + Sync>;

/// What a picture was drawn from. Any edit, or an image that arrives, makes it out of date.
#[derive(Clone)]
struct Stamp {
    doc: Weak<Document>,
    revision: i64,
    images: u64,
}

impl PartialEq for Stamp {
    fn eq(&self, other: &Self) -> bool {
        self.doc.ptr_eq(&other.doc) && (self.revision, self.images) == (other.revision, other.images)
    }
}

struct Shot {
    page: PageId,
    stamp: Stamp,
    /// `None` when the page draws nothing, or could not be drawn.
    pixels: Option<Pixels>,
}

#[derive(Default)]
struct State {
    shots: Vec<Shot>,
    drawing: Option<mpsc::Receiver<Shot>>,
}

#[derive(Default)]
pub(crate) struct Thumbnails {
    wake: Option<Wake>,
    generation: u64,
    state: RefCell<State>,
}

impl Thumbnails {
    /// How many pages keep a picture.
    const KEPT: usize = 32;

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn connect(&mut self, wake: Wake) {
        self.wake = Some(wake);
    }

    /// Moves with every picture that arrives.
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) fn clear(&mut self) {
        self.state.take();
        self.generation += 1;
    }

    #[cfg(test)]
    pub(super) fn drawing(&self) -> bool {
        self.state.borrow().drawing.is_some()
    }

    fn keep(&mut self, shot: Shot) {
        let shots = &mut self.state.get_mut().shots;
        shots.retain(|kept| kept.page != shot.page);
        shots.push(shot);
        if shots.len() > Self::KEPT { shots.remove(0); }
        self.generation += 1;
    }
}

impl Editor {
    fn thumbnail_stamp(&self) -> Stamp {
        Stamp { doc: Arc::downgrade(&self.doc), revision: self.revision(), images: self.images_seen }
    }

    /// The picture of `page` as it is now, or nothing while that is drawn.
    pub(super) fn page_thumbnail(&self, page: &PageId, size: [f32; 2]) -> Option<Pixels> {
        let thumbnails = &self.nav.pages;
        let wake = thumbnails.wake.clone().filter(|_| self.nav.rasters)?;
        let mut state = thumbnails.state.borrow_mut();
        let stamp = self.thumbnail_stamp();
        if let Some(shot) = state.shots.iter().find(|shot| shot.page == *page && shot.stamp == stamp) {
            return shot.pixels.clone();
        }
        if state.drawing.is_none() { state.drawing = self.draw_page(page.clone(), stamp, size, wake); }
        None
    }

    fn draw_page(&self, page: PageId, stamp: Stamp, [w, h]: [f32; 2], wake: Wake) -> Option<mpsc::Receiver<Shot>> {
        let (doc, images) = (self.doc.clone(), self.images.for_thumbnail());
        let (send, shots) = mpsc::channel();
        sheet_render::workers::spawn_background(move || {
            let prepared = sheet_render::lay_out_recorded(&doc, &page, &images);
            let pixels = sheet_render::capture::page_thumbnail(doc, prepared, &page, (w, h), 6., 2., &images).unwrap_or_else(|error| {
                eprintln!("[sheet] a page thumbnail could not be drawn ({error})");
                None
            });
            let _ = send.send(Shot { page, stamp, pixels });
            wake();
        }).ok()?;
        Some(shots)
    }

    /// Takes a picture that has arrived.
    pub(super) fn step_thumbnails(&mut self, headless: bool, tx: &mut Tx) -> bool {
        let state = self.nav.pages.state.get_mut();
        let Some(drawing) = &state.drawing else { return false };
        // A capture has no later frame for the picture to turn up in.
        let shot = if headless {
            drawing.recv_timeout(Duration::from_secs(20)).ok()
        } else {
            match drawing.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return false,
                shot => shot.ok(),
            }
        };
        state.drawing = None;
        if let Some(shot) = shot { self.nav.pages.keep(shot); }
        // The next picture is asked for as this one is shown.
        if headless { tx.wake_after(Duration::ZERO); }
        true
    }
}
