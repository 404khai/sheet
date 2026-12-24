//! What a guest sees and how the owner's updates change it.
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;

use rune::Live;
use sheet_model::guest::{Git, Guest, Held, Update};
use sheet_model::{Document, NodeId, PageId};
use sheet_render::Images;

use crate::camera::Camera;
use crate::page::{PageView, Shaders};

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Opening { slow: bool },
    Ready,
    Failed(String),
}

/// How an update has to be shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shown {
    /// Layers only moved: the frame on screen is composited again.
    Moved,
    Changed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tab {
    #[default]
    Layers,
    Guests,
    History,
}

type Ask = Arc<dyn Fn(&'static str)>;

enum Stale {
    Retrying,
    WaitingForDocument,
}

pub struct Viewer {
    pub phase: Phase,
    pub reconnecting: bool,
    pub doc: Arc<Document>,
    pub page: Option<PageView>,
    pub shaders: Shaders,
    pub images: Images,
    stale: HashMap<String, Stale>,
    ask_shader: Ask,
    first: PageId,
    pub held: Held,
    pub held_by: Live<[f32; 2]>,
    pub git: Git,
    pub guests: Vec<Guest>,
    pub you: String,
    pub accent: String,
    turn: u64,
    images_seen: u64,
    fonts_seen: u64,
    pub paint_waits: Cell<bool>,
    /// What is painted, when frames outside it were left out.
    pub painted: Cell<Option<[f32; 4]>>,

    pub camera: Camera,
    pub live_pan: Live<[f32; 2]>,
    pub live_zoom: Live<f32>,
    /// Set once the guest moves the camera; until then the page stays fitted.
    pub moved: bool,
    pub press: Option<Camera>,
    /// The canvas, in window points.
    pub viewport: [f32; 4],
    pub selected: Option<NodeId>,

    pub sidebar: Option<bool>,
    pub tab: Tab,
    pub narrow: Cell<bool>,
    pub pages_open: Option<bool>,
    pub dark: Option<bool>,
}

impl Viewer {
    pub fn new(images: Images, ask_shader: impl Fn(&'static str) + 'static, accent: String) -> Viewer {
        Viewer {
            phase: Phase::Opening { slow: false },
            reconnecting: false,
            doc: Arc::new(Document::empty("", "", 0.0)),
            page: None,
            shaders: Shaders::default(),
            images,
            stale: HashMap::new(),
            ask_shader: Arc::new(ask_shader),
            first: None,
            held: Held::default(),
            held_by: Live::new([0.0; 2]),
            git: Git::default(),
            guests: Vec::new(),
            you: String::new(),
            accent,
            turn: 0,
            images_seen: 0,
            fonts_seen: 0,
            paint_waits: Cell::new(false),
            painted: Cell::new(None),
            camera: Camera::default(),
            live_pan: Live::new([0.0; 2]),
            live_zoom: Live::new(1.0),
            moved: false,
            press: None,
            viewport: [0.0; 4],
            selected: None,
            sidebar: None,
            tab: Tab::default(),
            narrow: Cell::new(false),
            pages_open: None,
            dark: None,
        }
    }

    fn next_turn(&mut self) -> u64 {
        self.turn += 1;
        self.turn
    }

    pub fn apply(&mut self, update: Update) -> Shown {
        self.apply_updates([update])
    }

    /// Apply every delta in order, but only lay out the result that will reach the screen.
    pub fn apply_updates(&mut self, updates: impl IntoIterator<Item = Update>) -> Shown {
        let mut before = None;
        let mut retry_images = false;
        let mut shown = Shown::Moved;
        for mut update in updates {
            if let Some(held) = update.held.take() {
                if held.layers != self.held.layers { shown = Shown::Changed; }
                self.held_by.set(held.by);
                self.held = held;
            }
            if update == Update::default() { continue; }
            shown = Shown::Changed;
            if update.assets.is_some() { retry_images |= self.images.retry_failed(); }
            if let Some(doc) = update.document.take() {
                self.shaders.retry_failed();
                self.first = update.page.take().filter(|id| doc.is_page_node(id));
                before.get_or_insert_with(|| self.doc.clone());
                self.doc = Arc::from(doc);
            } else if let Some(change) = update.change.take() {
                before.get_or_insert_with(|| self.doc.clone());
                change.apply(Arc::make_mut(&mut self.doc));
            }
            self.apply_status(update);
        }
        if before.is_some() || retry_images {
            for (src, state) in self.stale.drain() {
                if matches!(state, Stale::WaitingForDocument) {
                    self.images.forget(&src);
                    retry_images = true;
                }
            }
        }
        if let Some(before) = before {
            self.show_document(&before, retry_images);
        } else if retry_images {
            self.retry_images();
        }
        shown
    }

    pub fn supply_image(&mut self, src: &str, image: Option<(rune::Pixels, (f32, f32))>) {
        self.stale.remove(src);
        self.images.supply(src, image);
    }

    pub fn stale_image(&mut self, src: String) {
        if let Some(state) = self.stale.get_mut(&src) {
            *state = Stale::WaitingForDocument;
            self.images.supply(&src, None);
        } else {
            self.images.forget(&src);
            self.stale.insert(src, Stale::Retrying);
            self.retry_images();
        }
    }

    fn retry_images(&mut self) {
        if let Some(page) = &self.page {
            self.relayout(page.id.clone());
            self.sync_shaders();
        }
    }

    fn apply_status(&mut self, update: Update) {
        if let Some(git) = update.git {
            if git == Git::default() && self.tab == Tab::History { self.tab = Tab::Layers; }
            self.git = git;
        }
        if let Some(guests) = update.guests { self.guests = guests; }
        if let Some(you) = update.you { self.you = you; }
        if let Some(accent) = update.accent { self.accent = accent; }
    }

    fn show_document(&mut self, before: &Document, retry_images: bool) {
        let turn = self.next_turn();
        let open = |id: &PageId| id.as_ref().is_none_or(|id| self.doc.is_page_node(id));
        match &mut self.page {
            Some(page) if open(&page.id) => {
                if retry_images {
                    *page = PageView::new(&self.doc, page.id.clone(), &self.images, turn);
                } else {
                    page.follow(before, &self.doc, &self.images, turn);
                }
            }
            // The page is gone, or this is the first one.
            _ => {
                self.page = Some(PageView::new(&self.doc, self.first.clone().filter(|id| self.doc.is_page_node(id)), &self.images, turn));
                self.selected = None;
                self.moved = false;
            }
        }
        if self.selected.as_ref().is_some_and(|id| !self.doc.nodes.contains_key(id)) { self.selected = None; }
        self.phase = Phase::Ready;
        self.reconnecting = false;
        self.sync_shaders();
        self.refit();
    }

    pub fn sync_shaders(&mut self) {
        let Some(page) = &self.page else { return };
        page.sync_shaders(&self.doc, &self.images, &mut self.shaders, |name| (self.ask_shader)(name));
    }

    pub fn repaint(&mut self) {
        let turn = self.next_turn();
        if let Some(page) = &mut self.page { page.repaint(turn); }
    }

    fn relayout(&mut self, id: PageId) {
        let turn = self.next_turn();
        self.page = Some(PageView::new(&self.doc, id, &self.images, turn));
        self.refit();
    }

    /// Takes up images and fonts that arrived since the last frame.
    pub fn settle(&mut self) -> bool {
        let (images, fonts) = (self.images.generation(), rune::text::font_epoch());
        let (new_images, new_fonts) = (images != self.images_seen, fonts != self.fonts_seen);
        (self.images_seen, self.fonts_seen) = (images, fonts);
        let Some(page) = &self.page else { return false };
        if !(new_images || new_fonts) { return false; }
        if new_fonts || page.waits {
            self.relayout(page.id.clone());
        } else if self.paint_waits.replace(false) || !self.shaders.sources.is_empty() {
            self.repaint();
        }
        self.sync_shaders();
        true
    }

    pub fn open_page(&mut self, id: PageId) {
        self.selected = None;
        self.moved = false;
        let changed = self.page.as_ref().is_none_or(|p| p.id != id);
        if changed {
            let turn = self.next_turn();
            self.page = Some(PageView::new(&self.doc, id, &self.images, turn));
        }
        if self.shaders.retry_failed() || changed { self.sync_shaders(); }
        self.refit();
    }

    /// Fits a layer, or the whole page.
    pub fn focus(&mut self, layer: Option<NodeId>) {
        self.selected = layer;
        self.moved = false;
        self.refit();
    }

    pub fn refit(&mut self) {
        let [_, _, w, h] = self.viewport;
        let Some(page) = &self.page else { return };
        if self.moved || w <= 0.0 || h <= 0.0 { return; }
        let layer = self.selected.as_ref().and_then(|id| page.outline.layers.iter().find(|l| &l.id == id));
        self.set_camera(Camera::fit(layer.map_or(page.outline.region, |l| l.rect), [w, h]));
    }

    fn set_camera(&mut self, camera: Camera) {
        self.camera = camera;
        self.live_pan.set([camera.x, camera.y]);
        self.live_zoom.set(camera.z);
    }

    /// Moves the camera for the guest. True when the frame on screen already holds everything
    /// the new view shows.
    pub fn steer(&mut self, next: Camera) -> bool {
        let before = self.camera;
        self.moved = true;
        self.set_camera(next);
        let percent = |z: f32| (z * 1000.0).round() as i32;
        percent(before.z) == percent(next.z) && self.painted.get().is_none_or(|[left, top, right, bottom]| {
            let [_, _, w, h] = self.viewport;
            let ([x, y], [r, b]) = (next.page([0.0; 2]), next.page([w, h]));
            x >= left && y >= top && r <= right && b <= bottom
        })
    }

    pub fn zoom(&mut self, factor: f32, at: Option<[f32; 2]>) -> bool {
        let [_, _, w, h] = self.viewport;
        let frames = self.page.iter().flat_map(|p| p.outline.layers.iter().map(|l| l.rect)).collect::<Vec<_>>();
        let next = self.camera.zoom(factor, at.unwrap_or([w / 2.0, h / 2.0]), [w, h], frames.into_iter());
        self.steer(next)
    }

    /// The view with a quarter screen more on each side, in page points.
    pub fn bounds(&self) -> Option<[f32; 4]> {
        let [_, _, w, h] = self.viewport;
        if w <= 0.0 || h <= 0.0 { return None; }
        let ([left, top], [right, bottom]) = (self.camera.page([-0.25 * w, -0.25 * h]), self.camera.page([1.25 * w, 1.25 * h]));
        Some([left, top, right, bottom])
    }
}
