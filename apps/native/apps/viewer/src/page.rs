//! One page of the shared design, laid out and ready to paint.
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use rune::{El, ElementShader, Live, Pixels, ShaderSpec, el, memo};
use sheet_css::StyledTree;
use sheet_layout::Layout;
use sheet_model::{Document, NodeId, PageId, frames::DeviceFrame};
use sheet_render::outline::{Outline, outline};
use sheet_render::paint::{Media, MediaFrame};
use sheet_render::{Images, Paint};

pub enum Program {
    Loading,
    Ready(ShaderSpec),
    Failed,
}

/// The shaders of the page as Rune draws them, by node.
#[derive(Default)]
pub struct Shaders {
    pub reduced: bool,
    pub sources: HashMap<&'static str, Program>,
    pictures: HashMap<(&'static str, String), Pixels>,
    nodes: HashMap<NodeId, ElementShader>,
}

impl Shaders {
    pub fn retry_failed(&mut self) -> bool {
        let count = self.sources.len();
        self.sources.retain(|_, p| !matches!(p, Program::Failed));
        count != self.sources.len()
    }
}

impl Media for Shaders {
    fn frame(&self, node: &str) -> Option<MediaFrame> {
        self.nodes.get(node).cloned().map(MediaFrame::Shader)
    }
}

pub struct PageView {
    pub id: PageId,
    pub styled: Arc<StyledTree>,
    pub layout: Arc<Layout>,
    pub outline: Outline,
    /// Counts whole repaints; `frame_turns` those of one top-level frame.
    turn: u64,
    frame_turns: HashMap<NodeId, u64>,
    pub waits: bool,
}

impl PageView {
    pub fn new(doc: &Document, id: PageId, images: &Images, turn: u64) -> PageView {
        let ((styled, layout), waits) = Images::awaiting(|| sheet_render::lay_out(doc, &id, images));
        let outline = outline(doc, &id, &styled, &layout);
        PageView { id, styled: Arc::new(styled), layout: Arc::new(layout), outline, turn, frame_turns: HashMap::new(), waits }
    }

    /// Follows an edit, laying out only the frames it touched when they stand alone.
    pub fn follow(&mut self, before: &Document, doc: &Document, images: &Images, turn: u64) {
        let frames = sheet_render::changed_frames(before, doc, &self.id, &self.layout);
        let (spliced, waits) = Images::awaiting(|| frames.filter(|frames| {
            frames.iter().all(|f| sheet_render::relayout_root_mut(doc, &self.id, images, &mut self.styled, &mut self.layout, f))
        }));
        let Some(frames) = spliced else {
            *self = PageView::new(doc, self.id.clone(), images, turn);
            return;
        };
        self.waits |= waits;
        self.frame_turns.extend(frames.into_iter().map(|f| (f, turn)));
        self.outline = outline(doc, &self.id, &self.styled, &self.layout);
    }

    pub fn repaint(&mut self, turn: u64) {
        self.turn = turn;
    }

    /// Rebuilds the page's shaders. `ask` is told each program that isn't here yet.
    pub fn sync_shaders(&self, doc: &Document, images: &Images, shaders: &mut Shaders, mut ask: impl FnMut(&'static str)) {
        shaders.nodes.clear();
        for b in self.layout.boxes.iter().filter(|b| !b.anonymous) {
            let node = &self.styled.nodes[b.styled];
            if !node.attributes.contains_key(sheet_shaders::NAME_ATTRIBUTE) { continue; }
            let Some(id) = node.node_id() else { continue };
            let Some((shader, params)) = sheet_shaders::info(doc.nodes.get(id)) else { continue };
            let name = shader.name.as_str();
            let source = shaders.sources.entry(name).or_insert_with(|| { ask(name); Program::Loading });
            let Program::Ready(source) = source else { continue };
            let src = params.image().unwrap_or_default().to_owned();
            let key = (name, src);
            if !shaders.pictures.contains_key(&key) {
                let given = if key.1.is_empty() { None } else { images.get(&key.1).map(|(px, _)| px) };
                if (key.1.is_empty() || given.is_some()) && let Some(made) = sheet_shaders::element::picture(shader, given.as_ref()) {
                    shaders.pictures.insert(key.clone(), made);
                }
            }
            let drawn = sheet_shaders::element::element(shader, &params, source, shaders.pictures.get(&key), !shaders.reduced);
            shaders.nodes.insert(id.to_owned(), drawn);
        }
    }

    fn holds_shader(&self, i: usize, shaders: &Shaders) -> bool {
        let b = &self.layout.boxes[i];
        self.styled.nodes[b.styled].node_id().is_some_and(|id| shaders.nodes.contains_key(id))
            || b.children.iter().any(|&c| self.holds_shader(c, shaders))
    }

    /// The top-level layer holding `id`.
    fn top(&self, doc: &Document, id: &str) -> Option<NodeId> {
        let tops = &self.layout.boxes.first()?.children;
        let mut at = id;
        loop {
            if self.layout.by_node.get(at).is_some_and(|b| tops.contains(b)) { return Some(at.to_owned()); }
            at = doc.nodes.get(at)?.parent_id()?;
        }
    }

    /// The page at actual size, from what shows in `bounds`. The flag says whether an image is
    /// still on its way, and the bounds come back when something outside them was left out.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(&self, doc: &Document, images: &Images, shaders: &Shaders, held: &[NodeId], by: &Live<[f32; 2]>, zoom: f32, scale: f32, bounds: Option<[f32; 4]>) -> (El, bool, Option<[f32; 4]>) {
        let paint = Paint { layout: &self.layout, styled: &self.styled, doc, media: shaders, images, skip: None, scale };
        let held_tops: Vec<NodeId> = held.iter().filter_map(|id| self.top(doc, id)).collect();
        let id_of = |r: usize| self.styled.nodes[self.layout.boxes[r].styled].node_id();
        let all = paint.roots();
        let visible: Vec<(usize, usize)> = all.iter().copied().enumerate().filter(|&(_, r)| {
            id_of(r).is_some_and(|id| held_tops.iter().any(|t| t == id)) || !bounds.is_some_and(|b| paint.clipped_outside(r, b))
        }).collect();
        let lod = sheet_render::canvas_lod(zoom, visible.len());
        let cached = lod.is_none() && visible.len() <= 24;
        let live = |id: &str| held.iter().any(|h| h == id).then(|| el().absolute(0.0, 0.0).live_offset(by));
        let wrap = |id: &str, rect, clips, content| match doc.nodes.get(id).and_then(DeviceFrame::of) {
            Some(device) => sheet_render::device::wrap(device, rect, clips, content, None),
            None => content,
        };
        let mut waits = false;
        let mut world = el().key("world").size(self.layout.size.0, self.layout.size.1);
        for &(n, r) in &visible {
            let id = id_of(r);
            let holds = id.is_some_and(|id| held_tops.iter().any(|t| t == id));
            let key = id.map_or_else(|| format!("root/{n}"), |id| format!("root/{id}"));
            let turn = id.and_then(|id| self.frame_turns.get(id)).copied().unwrap_or(0).max(self.turn);
            let mut version = std::hash::DefaultHasher::new();
            (turn, holds.then_some(held), lod.map(f32::to_bits), cached, scale.to_bits()).hash(&mut version);
            let (paint, live, wrap, waits) = (&paint, &live, &wrap, &mut waits);
            world = world.child(memo(key.clone(), version.finish(), move || {
                let (painted, awaited) = Images::awaiting(|| match lod {
                    Some(lod) => paint.boxed_lod(r, [0.0; 2], lod, live, wrap),
                    None => paint.boxed_with(r, [0.0; 2], live, wrap),
                });
                *waits |= awaited;
                let painted = painted.unwrap_or_else(el).key(key);
                // A still frame is a texture while the camera moves; one that moves draws live.
                let b = &paint.layout.boxes[r];
                if cached && !holds && b.paints_inside() && !self.holds_shader(r, shaders) { painted.cache() } else { painted }
            }));
        }
        (world, waits, bounds.filter(|_| visible.len() < all.len()))
    }
}
