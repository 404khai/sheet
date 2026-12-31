//! Lays out the pages nobody has opened yet while the editor is quiet, one at a
//! time on the background workers, so switching to one only has to draw it.

use std::collections::HashSet;
use std::sync::{Arc, Weak, mpsc};
use std::time::Duration;

use sheet_css::StyledTree;
use sheet_layout::Layout;
use sheet_model::{Document, NodeId, PageId};
use sheet_render::Images;

use super::{CachedPageLayout, Editor, PAGE_CACHE_BYTES, PAGES_CACHED, layout_bytes, next_canvas_epoch, node_bytes};

type Wake = Arc<dyn Fn() + Send + Sync>;

/// How long the document must hold still, so a burst of edits lays out no pages.
const QUIET: f64 = 0.25;

struct Ready {
    page: PageId,
    styled: Arc<StyledTree>,
    layout: Arc<Layout>,
    images: u64,
    settled: bool,
}

#[derive(Default)]
pub(crate) struct PagesAhead {
    doc: Weak<Document>,
    images: u64,
    since: f64,
    /// Every page of `doc`, listed once: finding them reads all its roots.
    pages: Option<Vec<PageId>>,
    /// Pages with nothing more to do until the document or its images change.
    done: HashSet<PageId>,
    running: Option<(Weak<Document>, mpsc::Receiver<Ready>)>,
}

/// Frees a page's trees away from the UI thread, where a large one takes several frames.
pub(super) fn release<T: Send + 'static>(old: T) {
    // A pool that cannot start drops the job, and `old` with it, here.
    let _ = sheet_render::workers::spawn_background(move || drop(old));
}

impl Editor {
    pub(crate) fn lay_out_pages_ahead(&mut self, clock: f64, wake: Option<&Wake>, tx: &mut rune::Tx) {
        if cfg!(target_arch = "wasm32") { return; }
        if let Some((doc, results)) = &self.pages_ahead.running {
            let current = doc.as_ptr() == Arc::as_ptr(&self.doc);
            match results.try_recv() {
                Ok(ready) => {
                    self.pages_ahead.running = None;
                    if current { self.keep_page_ahead(ready); } else { release((ready.styled, ready.layout)); }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.pages_ahead.running = None,
                Err(mpsc::TryRecvError::Empty) => {
                    if wake.is_none() { tx.wake_after(Duration::from_millis(50)); }
                    return;
                }
            }
        }
        let ahead = &mut self.pages_ahead;
        if ahead.doc.as_ptr() != Arc::as_ptr(&self.doc) || ahead.images != self.images_seen {
            // The first pages after opening are the ones someone may go to right away.
            let opened = ahead.doc.strong_count() == 0 && ahead.since == 0.;
            *ahead = PagesAhead { doc: Arc::downgrade(&self.doc), images: self.images_seen, since: if opened { clock - QUIET } else { clock }, ..Default::default() };
        }
        let due = self.pages_ahead.since + QUIET;
        if clock < due {
            tx.wake_at(due);
            return;
        }
        if !self.gesture.is_idle() { return; }
        let Some(page) = self.next_page_ahead() else { return };
        self.pages_ahead.done.insert(page.clone());
        let (doc, images, generation) = (self.doc.clone(), self.images.measuring(), self.images_seen);
        let (send, results) = mpsc::channel();
        let (wake, quiet) = (wake.cloned(), wake.is_none());
        let started = sheet_render::workers::spawn_background(move || {
            let ((laid, awaits), failed) = Images::failing(|| Images::awaiting(|| sheet_render::lay_out(&doc, &page, &images)));
            if !awaits {
                let _ = send.send(Ready { page, styled: Arc::new(laid.0), layout: Arc::new(laid.1), images: generation, settled: !failed });
            }
            drop(send);
            if let Some(wake) = wake { wake(); }
        });
        if started.is_ok() {
            self.pages_ahead.running = Some((Arc::downgrade(&self.doc), results));
            if quiet { tx.wake_after(Duration::from_millis(50)); }
        }
    }

    /// The layout kept for a page that is not on screen, if it still matches the document.
    pub(crate) fn page_layout(&self, page: &PageId) -> Option<&Layout> {
        self.page_layouts.iter()
            .find(|(kept, cached)| kept == page && cached.doc.as_ptr() == Arc::as_ptr(&self.doc))
            .map(|(_, cached)| &*cached.layout)
    }

    #[cfg(test)]
    pub(crate) fn forget_page_layouts(&mut self) {
        self.page_layouts.clear();
        self.pages_ahead = Default::default();
    }

    #[cfg(test)]
    pub(crate) fn pages_ready(&self) -> bool {
        self.page_layouts.len() + 1 == self.doc.pages().len()
    }

    /// The nearest page after this one without a layout, that would fit beside those kept.
    fn next_page_ahead(&mut self) -> Option<PageId> {
        if self.page_layouts.len() + 1 >= PAGES_CACHED { return None; }
        let pages = self.pages_ahead.pages.get_or_insert_with(|| self.doc.pages().into_iter().map(|p| p.id).collect());
        if pages.len() < 2 { return None; }
        let at = pages.iter().position(|p| *p == self.page).unwrap_or(0);
        let page = pages[at + 1..].iter().chain(&pages[..at])
            .find(|p| !self.pages_ahead.done.contains(p) && !self.page_layouts.iter().any(|(kept, _)| kept == *p))?.clone();
        let nodes: usize = self.doc.visible_roots(&page).iter().map(|id| self.count_layers(id)).sum();
        if nodes * node_bytes() > self.page_cache_room() {
            self.pages_ahead.done.insert(page);
            return self.next_page_ahead();
        }
        Some(page)
    }

    fn count_layers(&self, root: &NodeId) -> usize {
        let mut stack = vec![root];
        let mut count = 0;
        while let Some(id) = stack.pop() {
            count += 1;
            stack.extend(self.index.children(id));
        }
        count
    }

    fn page_cache_room(&self) -> usize {
        let kept: usize = self.page_layouts.iter().map(|(_, c)| layout_bytes(&c.styled, &c.layout)).sum();
        PAGE_CACHE_BYTES.saturating_sub(kept + layout_bytes(&self.styled, &self.layout))
    }

    fn keep_page_ahead(&mut self, ready: Ready) {
        let fits = layout_bytes(&ready.styled, &ready.layout) <= self.page_cache_room();
        if !fits || ready.page == self.page || (ready.images != self.images_seen && !ready.settled)
            || self.page_layouts.iter().any(|(page, _)| *page == ready.page)
        {
            return release((ready.styled, ready.layout));
        }
        // First in line to go when a visited page needs the room.
        self.page_layouts.insert(0, (ready.page, CachedPageLayout {
            doc: Arc::downgrade(&self.doc),
            images_gen: ready.images,
            settled: ready.settled,
            styled: ready.styled,
            layout: ready.layout,
            canvas_gen: next_canvas_epoch(),
            frame_gens: Default::default(),
        }));
    }

    /// Keeps the other pages' layouts through an edit from `before` that stayed on this page.
    pub(super) fn carry_page_layouts(&mut self, before: Option<&Arc<Document>>) {
        if self.page_layouts.is_empty() { return; }
        let doc = Arc::as_ptr(&self.doc);
        let carried = before.is_some_and(|before| {
            Arc::as_ptr(before) != doc && self.page_layouts.iter().any(|(_, c)| c.doc.as_ptr() == Arc::as_ptr(before))
                && edited_only(before, &self.doc, &self.page)
        });
        let images = self.images_seen;
        let mut gone = Vec::new();
        for (page, mut cached) in std::mem::take(&mut self.page_layouts) {
            if carried && before.is_some_and(|before| cached.doc.as_ptr() == Arc::as_ptr(before)) {
                cached.doc = Arc::downgrade(&self.doc);
            }
            if cached.doc.as_ptr() == doc && cached.fits_images(images) {
                self.page_layouts.push((page, cached));
            } else {
                gone.push((cached.styled, cached.layout));
            }
        }
        if !gone.is_empty() { release(gone); }
    }
}

/// Whether everything that differs between two revisions is on `page`.
fn edited_only(before: &Document, after: &Document, page: &PageId) -> bool {
    if before.stylesheets != after.stylesheets
        || before.stylesheet_order != after.stylesheet_order
        || before.components != after.components
        || before.instances != after.instances
        || before.metadata.page != after.metadata.page
        || before.metadata.layer_states != after.metadata.layer_states
    {
        return false;
    }
    let here = |doc: &Document, id: &str| sheet_render::page_of(doc, id) == *page;
    after.nodes.iter().all(|(id, node)| match before.nodes.get(id) {
        Some(old) if std::ptr::eq(old, node) || old == node => true,
        Some(_) => here(before, id) && here(after, id),
        None => here(after, id),
    }) && (Arc::ptr_eq(&before.index(), &after.index())
        || before.nodes.keys().all(|id| after.nodes.contains_key(id) || here(before, id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_model::{Operation, Transaction, html::Target};

    fn paged() -> (sheet_db::Db, Editor, PageId) {
        let (db, mut ed) = super::super::tests::editor();
        ed.add_frame(&db, 400., 300., "Home");
        ed.add_page(&db);
        let page = ed.page.clone();
        let html = "<style>p{color:red}</style><main style='position:absolute;left:0;top:0;width:300px;height:200px'><p>One</p><img src='asset:gone'></main>";
        let plan = ed.doc.import_html(html, Target::Append { parent: page.as_deref() }).expect("html");
        ed.transact(&db, Transaction::new("Screen", plan.operations));
        ed.set_page(None);
        ed.page_layouts.clear();
        (db, ed, page)
    }

    fn settle(ed: &mut Editor, clock: f64) {
        let mut tx = rune::Tx::default();
        for _ in 0..500 {
            ed.lay_out_pages_ahead(clock, None, &mut tx);
            if ed.pages_ahead.running.is_none() { return; }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the page never arrived");
    }

    #[test]
    fn an_unopened_page_is_ready_and_matches_a_fresh_layout() {
        let (_db, mut ed, page) = paged();
        settle(&mut ed, 1.);
        assert_eq!(ed.page_layouts.len(), 1);
        let ready = ed.page_layouts[0].1.layout.clone();
        ed.set_page(page);
        assert!(Arc::ptr_eq(&ed.layout, &ready), "switching only draws");
        let fresh = sheet_render::lay_out(&ed.doc, &ed.page, &ed.images).1;
        assert_eq!(fresh.by_node, ready.by_node);
        assert!(fresh.boxes.iter().zip(&ready.boxes).all(|(a, b)| a.rect == b.rect && a.children == b.children));
    }

    #[test]
    fn edits_keep_other_pages_unless_they_reach_them() {
        let (db, mut ed, page) = paged();
        settle(&mut ed, 1.);
        ed.add_frame(&db, 100., 100., "Here");
        assert_eq!(ed.page_layouts.len(), 1);
        let sheet = ed.doc.stylesheets.keys().next().expect("rules").clone();
        ed.transact(&db, Transaction::new("Rules", vec![Operation::StylesheetDelete { id: sheet }]));
        assert!(ed.page_layouts.is_empty(), "a rule can reach any page");
        let mut tx = rune::Tx::default();
        ed.lay_out_pages_ahead(5., None, &mut tx);
        assert!(ed.pages_ahead.running.is_none(), "wait for the edits to stop");
        settle(&mut ed, 6.);
        settle(&mut ed, 6.);
        assert_eq!(ed.page_layouts.len(), 1);
        assert_eq!(ed.page_layouts[0].0, page);
    }
}
