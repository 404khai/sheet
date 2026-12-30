//! Live canvas playback. Session state and sampled styles never reach the transaction log.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use rune::{Drag, Key, KeyEvent, Phase, Tx};
use sheet_css::cascade::{DynamicState, LiveInputs};
use sheet_css::style::Overflow;
use sheet_model::frames::{DeviceFrame, IPHONE_18_PRO};
use sheet_model::controls::{Change, Controls};
use sheet_model::interactions::{Action, PreviewDevice, Transition, Trigger, web_url};
use sheet_model::{Document, Node, NodeId, PageId};

use crate::{App, editor::Editor, icons::solid, playback::Playback};

mod focus;
mod inline;
pub(crate) mod mobile;
mod restyle;
mod stage;
mod targets;
mod three;
mod touch;
pub(crate) use focus::FocusMotion;
pub(crate) use targets::Targets;

pub(crate) type Frame = (
    Arc<Document>,
    Arc<sheet_css::StyledTree>,
    Arc<sheet_layout::Layout>,
);
type Declarations = HashMap<NodeId, BTreeMap<String, String>>;

pub(crate) struct Prototype {
    pub current: NodeId,
    /// An inline session keeps the authored frame geometry, neighbours and camera.
    inline: bool,
    /// The frame last clicked. Pointing at a frame starts it, but only a click
    /// lets it take the wheel from the canvas.
    entered: Option<NodeId>,
    /// Names the picture in `render`. The canvas repaints this frame when it moves.
    paint_gen: u64,
    stage: stage::Stage,
    /// `render` holds only the current frame and its page box, not the page.
    isolated: bool,
    /// The page has to paint again, because it stopped or started running whole.
    repaint: bool,
    pub hovered: Option<NodeId>,
    pub(crate) scenes: three::Scenes,
    scene_ids: Vec<NodeId>,
    pub focused: Option<NodeId>,
    active: Option<NodeId>,
    key_focus: bool,
    hotspots_until: Option<f64>,
    pub render: Option<Frame>,
    basis: Option<Frame>,
    /// What the session changed since the last refresh, in any frame.
    changed: HashSet<NodeId>,
    /// Which other frames respond to input, given what the session changed in them.
    playable: RefCell<HashMap<NodeId, bool>>,
    inputs: LiveInputs,
    sampled_at: f64,
    declarations: Declarations,
    animations: HashMap<NodeId, Playback>,
    transitions: HashMap<NodeId, crate::playback::LiveTransition>,
    attrs: HashMap<NodeId, BTreeMap<String, Option<String>>>,
    animation_names: HashMap<NodeId, String>,
    texts: HashMap<NodeId, String>,
    /// Where the menus and dialogs opened in this session go.
    placed: HashMap<NodeId, Vec<(&'static str, String)>>,
    /// What is closing, and when its last animation is over and it can go.
    leaving: HashMap<NodeId, Option<f64>>,
    /// Tooltips and submenus, by what opens them.
    hovers: Vec<(NodeId, NodeId)>,
    fields: HashMap<NodeId, rune::TextEdit>,
    animating: bool,
    scroll: HashMap<NodeId, [f32; 2]>,
    touch: Option<touch::Touch>,
    momentum: Option<touch::Momentum>,
    timers: Vec<(f64, NodeId, String, u32)>,
    visible: HashSet<NodeId>,
    scroll_triggers: Vec<NodeId>,
    revision: i64,
    canvas_version: u64,
    mode: Option<String>,
    trail: Vec<NodeId>,
    original: CanvasOrigin,
    camera: Option<Camera>,
}

struct CanvasOrigin {
    page: PageId,
    selection: Option<NodeId>,
    pan: [f32; 2],
    zoom: f32,
    fitted: bool,
    inline_frame: Option<NodeId>,
}

impl CanvasOrigin {
    fn capture(ed: &Editor, inline_frame: Option<NodeId>) -> Self {
        Self { page: ed.page.clone(), selection: ed.selected.clone(), pan: ed.pan, zoom: ed.zoom, fitted: ed.fitted, inline_frame }
    }
}

struct Camera {
    from: [f32; 2],
    to: [f32; 2],
    start: f64,
}

/// The kind of screen a frame is, from its width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Device {
    Desktop,
    Tablet,
    Phone,
}

impl Device {
    /// `None` for boxes too small to be a screen, such as a label beside the frames.
    fn of(width: f32, height: f32) -> Option<Self> {
        match PreviewDevice::for_screen(width, height) {
            PreviewDevice::Frame => None,
            PreviewDevice::Phone => Some(Self::Phone),
            PreviewDevice::Tablet => Some(Self::Tablet),
            PreviewDevice::Desktop => Some(Self::Desktop),
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Desktop => tr!("Desktop"),
            Self::Tablet => tr!("Tablet"),
            Self::Phone => tr!("Phone"),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Tablet => "tablet",
            Self::Phone => "phone",
        }
    }
}

fn screen_preset(doc: &Document, frame: &str, width: f32, height: f32) -> Option<DeviceFrame> {
    let node = doc.nodes.get(frame)?;
    DeviceFrame::of(node).or_else(|| DeviceFrame::mobile_preset(&node.as_element()?.attributes, width, height))
}

fn phone_size(doc: &Document, frame: &str, width: f32, height: f32) -> (f32, f32) {
    let phone = screen_preset(doc, frame, width, height).map_or(IPHONE_18_PRO, |d| d.preset);
    phone.screen_size(width)
}

pub(crate) fn frame_for(doc: &Document, id: &str) -> Option<NodeId> {
    let mut at = doc.nodes.get(id)?;
    while let Some(parent) = at.parent_id().filter(|id| !doc.is_page_node(id)) {
        at = doc.nodes.get(parent)?;
    }
    (at.as_element().is_some() && !doc.is_page_node(at.id())).then(|| at.id().to_owned())
}

fn tree_ids(doc: &Document, root: &str) -> Vec<NodeId> {
    std::iter::once(root.to_owned())
        .chain(doc.descendants(&doc.index(), root))
        .collect()
}

fn focusable(doc: &Document, id: &str) -> bool {
    doc.element(id).is_some_and(|e| {
        !e.attributes.contains_key("disabled")
            && !e
                .attributes
                .get("tabindex")
                .is_some_and(|value| value == "-1")
            && (e.attributes.contains_key("tabindex")
                || matches!(
                    e.tag.as_str(),
                    "input" | "textarea" | "button" | "select" | "summary"
                )
                || (e.tag == "a" && e.attributes.contains_key("href"))
                || doc
                    .interactions(id)
                    .iter()
                    .any(|item| item.trigger == Trigger::Click))
    })
}

fn parent_chain(doc: &Document, from: Option<&str>, frame: &str) -> Vec<NodeId> {
    let mut ids = Vec::new();
    let mut at = from;
    while let Some(id) = at {
        ids.push(id.to_owned());
        if id == frame {
            return ids;
        }
        at = doc.nodes.get(id).and_then(Node::parent_id);
    }
    Vec::new()
}

/// Moves what is inside each scrolled container.
fn scroll_boxes(render: &mut Frame, scroll: &HashMap<NodeId, [f32; 2]>) {
    fn offset(
        layout: &mut sheet_layout::Layout,
        styled: &sheet_css::StyledTree,
        scroll: &HashMap<NodeId, [f32; 2]>,
        i: usize,
        delta: [f32; 2],
    ) {
        if delta != [0.0; 2] {
            let b = Arc::make_mut(&mut layout.boxes[i]);
            b.rect[0] += delta[0];
            b.rect[1] += delta[1];
        }
        let b = &layout.boxes[i];
        let own = (!b.anonymous)
            .then(|| styled.nodes[b.styled].node_id())
            .flatten()
            .and_then(|id| scroll.get(id))
            .copied()
            .unwrap_or([0.0; 2]);
        for child in b.children.clone() {
            offset(layout, styled, scroll, child, [delta[0] - own[0], delta[1] - own[1]]);
        }
    }
    // An animation can shorten the content for a moment. Draw within its limit,
    // but keep the stored offset for when it grows back.
    let shown: HashMap<_, _> = scroll.iter().filter_map(|(id, offset)| {
        let limit = targets::scroll_limit(&render.2, *render.2.by_node.get(id)?);
        Some((id.clone(), std::array::from_fn(|axis| offset[axis].clamp(0., limit[axis]))))
    }).collect();
    if shown.is_empty() { return; }
    let layout = Arc::make_mut(&mut render.2);
    offset(layout, &render.1, &shown, 0, [0.0; 2]);
    layout.recompute_bounds(&render.1);
}

impl Prototype {
    fn new(ed: &Editor, frame: NodeId) -> Self {
        Self {
            current: frame,
            inline: false,
            entered: None,
            paint_gen: 0,
            stage: Default::default(),
            isolated: false,
            repaint: false,
            hovered: None,
            scenes: Default::default(),
            scene_ids: Vec::new(),
            focused: None,
            active: None,
            key_focus: false,
            hotspots_until: None,
            render: None,
            basis: None,
            changed: HashSet::new(),
            playable: Default::default(),
            inputs: LiveInputs::new(),
            sampled_at: 0.,
            declarations: HashMap::new(),
            animations: HashMap::new(),
            transitions: HashMap::new(),
            attrs: HashMap::new(),
            animation_names: HashMap::new(),
            texts: HashMap::new(),
            placed: HashMap::new(),
            leaving: HashMap::new(),
            hovers: Vec::new(),
            fields: HashMap::new(),
            animating: false,
            scroll: HashMap::new(),
            touch: None,
            momentum: None,
            timers: Vec::new(),
            visible: HashSet::new(),
            scroll_triggers: Vec::new(),
            revision: ed.revision(),
            canvas_version: ed.version,
            mode: None,
            trail: Vec::new(),
            original: CanvasOrigin::capture(ed, None),
            camera: None,
        }
    }

    fn state(&self) -> DynamicState<'_> {
        DynamicState {
            hovered: self.hovered.as_deref(),
            active: self.active.as_deref(),
            focus: self.focused.as_deref(),
            focus_visible: self.key_focus,
        }
    }

    fn reset_frame(&mut self, doc: &Document, clock: f64) {
        for id in std::mem::take(&mut self.leaving).into_keys() { self.set(id, "hidden", Some(String::new())); }
        self.scenes = Default::default();
        self.playable.get_mut().clear();
        self.hovered = None;
        self.focused = None;
        self.active = None;
        if !self.inline && self.original.inline_frame.is_none() { self.scroll.clear(); }
        self.hotspots_until = None;
        self.key_focus = false;
        self.touch = None;
        self.momentum = None;
        self.visible.clear();
        self.animations.clear();
        self.animating = false;
        self.transitions.clear();
        self.declarations.clear();
        self.timers = tree_ids(doc, &self.current)
            .iter()
            .flat_map(|id| doc.interactions(id).into_iter().filter_map(move |item| match item.trigger {
                Trigger::AfterDelay { ms } => Some((clock + f64::from(ms) / 1000.0, id.clone(), item.id, ms)),
                _ => None,
            }))
            .collect();
    }

    fn phone_viewport(&self, ed: &Editor) -> Option<(f32, f32)> {
        if self.inline { return None; }
        let [_, _, w, h] = ed.layout.boxes[*ed.layout.by_node.get(&self.current)?].rect;
        (ed.screen_device(&self.current) == Some(Device::Phone)).then(|| phone_size(&ed.doc, &self.current, w, h))
    }

    fn runtime_doc(&self, ed: &Editor, base: &Document, frame: &str) -> Document {
        let doc: &Document = &ed.doc;
        let mut live = base.clone();
        let current = frame == self.current;
        // A phone screen plays inside the phone mockup, at the phone's shape, scrolling.
        if let Some(size) = self.phone_viewport(ed).filter(|_| current)
            && let Some(device) = screen_preset(doc, frame, size.0, size.1).or_else(|| IPHONE_18_PRO.device())
            && let Some(Node::Element(root)) = live.nodes.get_mut(&self.current)
        {
            root.attributes
                .entry(sheet_model::frames::DEVICE_ATTRIBUTE.into())
                .or_insert_with(|| device.id.into());
            PreviewDevice::Phone.apply_viewport(root, size);
        }
        // Keep the authored size and casing inline and on tablets. When the
        // page runs whole, screens scrolled earlier are in it too.
        for id in std::iter::once(frame).chain(self.scroll.keys().map(String::as_str)) {
            if frame_for(doc, id).as_deref() == Some(id) && ed.scrolls_as_screen(id)
                && let Some(Node::Element(root)) = live.nodes.get_mut(id)
            {
                root.styles.insert("overflow-y".into(), "scroll !important".into());
            }
        }
        for (id, attrs) in &self.attrs {
            let Some(Node::Element(node)) = live.nodes.get_mut(id) else {
                continue;
            };
            for (name, value) in attrs {
                if let Some(value) = value {
                    node.attributes.insert(name.into(), value.clone());
                } else {
                    node.attributes.remove(name.as_str());
                }
            }
        }
        for (id, text) in &self.texts {
            if let Some(Node::Text(node)) = live.nodes.get_mut(id) {
                node.text.clone_from(text);
            }
        }
        for (id, styles) in &self.placed {
            let Some(Node::Element(node)) = live.nodes.get_mut(id) else { continue };
            node.styles.extend(styles.iter().map(|(key, value)| ((*key).into(), value.clone())));
            if node.attributes.contains_key("hidden") { continue; }
            // `z-index` orders siblings only, so what holds an open popup goes over the rest too.
            for id in parent_chain(doc, Some(id), frame).iter().skip(1).filter(|id| *id != frame) {
                if let Some(Node::Element(node)) = live.nodes.get_mut(id) {
                    node.styles.insert("z-index".into(), "50".into());
                    if node.styles.get("position").is_none_or(|p| p == "static") {
                        node.styles.insert("position".into(), "relative".into());
                    }
                }
            }
        }
        for (id, name) in &self.animation_names {
            if let Some(Node::Element(node)) = live.nodes.get_mut(id) {
                node.styles.insert("animation-name".into(), name.clone());
            }
        }
        if let Some(mode) = self.mode.as_ref().filter(|_| current) {
            for id in [
                Some(self.current.as_str()),
                doc.nodes.get(&self.current).and_then(Node::parent_id),
            ]
            .into_iter()
            .flatten()
            {
                if let Some(Node::Element(node)) = live.nodes.get_mut(id) {
                    node.attributes.insert("data-theme".into(), mode.clone());
                }
            }
        }
        live
    }

    fn viewport(&self, ed: &Editor) -> (f32, f32) {
        if self.inline { return sheet_render::page_box(&ed.doc, &ed.page); }
        if let Some(size) = self.phone_viewport(ed) {
            return size;
        }
        (|| {
            let layout = &ed.layout;
            let [_, _, w, h] = layout.boxes[*layout.by_node.get(&self.current)?].rect;
            (w > 0.0 && h > 0.0).then_some((w, h))
        })()
        .unwrap_or_else(|| sheet_render::page_box(&ed.doc, &ed.page))
    }

    /// Refresh the authored cascade and layout after input or a saved design update.
    fn refresh(&mut self, ed: &Editor, clock: f64) {
        let base = self.set_stage(ed);
        let mut doc = self.runtime_doc(ed, &base, &self.current);
        let viewport = self.viewport(ed);
        let (mut styled, mut layout) = sheet_render::lay_out_live_in(&doc, &ed.page, viewport, &ed.images, self.state());
        // Maximized, no other frame shows.
        if self.isolated && self.inline && !stage::keeps_place(ed, &styled, &self.current) {
            let page = self.run_whole(ed);
            doc = self.runtime_doc(ed, &page, &self.current);
            (styled, layout) = sheet_render::lay_out_live_in(&doc, &ed.page, viewport, &ed.images, self.state());
        }
        let state = self.state();
        let env = sheet_css::Env { viewport };
        let sizes = sheet_render::container_sizes(&styled, &layout);
        let elements = tree_ids(&doc, &self.current);
        let hovers = if elements.iter().any(|id| doc.element(id).is_some_and(|e| e.attributes.contains_key("aria-expanded"))) {
            Controls::new(&doc, &self.current).hovers()
        } else {
            Vec::new()
        };
        let scroll_triggers = elements.iter().filter(|id| {
            doc.interactions(id).iter().any(|item| item.trigger == Trigger::ScrollInto)
        }).cloned().collect();
        let mut scene_ids = Vec::new();
        let ids = elements.into_iter().filter(|id| {
            let Some(e) = doc.element(id) else { return false };
            if e.attributes.contains_key(sheet_model::three::ATTRIBUTE) { scene_ids.push(id.clone()); }
            true
        }).collect();
        let roots = doc.visible_roots(&ed.page);
        let live = sheet_css::StyledTree::live_styles(&doc, &roots, env, &sizes, state, &ids);
        self.scene_ids = scene_ids;
        self.scroll_triggers = scroll_triggers;
        self.hovers = hovers;
        self.inputs = live.inputs;
        // What is not shown has no motion, and starts it over when it comes back.
        let mut declarations = live.declarations;
        declarations.retain(|id, _| layout.by_node.contains_key(id) || doc.element(id).is_some_and(|e| e.namespace != sheet_model::Namespace::Html));
        self.update_tracks(&doc, declarations, clock, viewport, true, &layout);
        if self.leave(clock) {
            return self.refresh(ed, clock);
        }
        self.basis = Some((Arc::new(doc), Arc::new(styled), Arc::new(layout)));
        if !self.changed.is_empty() || self.revision != ed.revision() || self.canvas_version != ed.version {
            self.playable.get_mut().clear();
        }
        self.changed.clear();
        self.clamp_scroll();
        self.revision = ed.revision();
        self.canvas_version = ed.version;
        self.sample(ed, clock);
    }

    /// Leaving a maximized phone, or an edit, can shorten how far a container scrolls.
    /// While maximized, other frames keep offsets that only their own maximized size allows.
    fn clamp_scroll(&mut self) {
        let Some((doc, _, layout)) = &self.basis else { return };
        for (id, offset) in &mut self.scroll {
            let Some(&index) = layout.by_node.get(id) else { continue };
            if !self.inline && frame_for(doc, id).as_deref() != Some(self.current.as_str()) { continue; }
            let limit = targets::scroll_limit(layout, index);
            for axis in 0..2 { offset[axis] = offset[axis].clamp(0., limit[axis]); }
        }
    }

    /// Hides what has finished closing, and says whether anything was.
    fn leave(&mut self, clock: f64) -> bool {
        let mut gone = Vec::new();
        for (id, until) in &mut self.leaving {
            if until.is_none() {
                *until = self.animations.get(id).filter(|track| track.start == clock).and_then(Playback::ends);
            }
            if until.is_none_or(|at| at <= clock) { gone.push(id.clone()); }
        }
        for id in &gone {
            self.leaving.remove(id);
            self.set(id.clone(), "hidden", Some(String::new()));
        }
        !gone.is_empty()
    }

    fn update_tracks(&mut self, doc: &Document, declarations: Declarations, clock: f64, viewport: (f32, f32), full: bool, layout: &sheet_layout::Layout) {
        if full {
            self.animations.retain(|id, _| declarations.contains_key(id));
            self.transitions.retain(|id, _| declarations.contains_key(id));
            self.declarations.retain(|id, _| declarations.contains_key(id));
        }
        let first = self.declarations.is_empty();
        for (id, values) in declarations {
            // A panel already open when Play starts, such as an accordion's, did not just open.
            let settled = first && doc.element(&id).is_some_and(|e| {
                e.attributes.get("data-state").is_some_and(|s| s == "open") && e.attributes.contains_key("id") && !e.attributes.contains_key("data-side")
            });
            let previous = self.declarations.get(&id);
            if previous == Some(&values) { continue; }
            let animation_changed = previous.is_none_or(|old| {
                old.iter()
                    .filter(|(key, _)| key.starts_with("animation"))
                    .ne(values
                        .iter()
                        .filter(|(key, _)| key.starts_with("animation")))
            });
            if animation_changed {
                self.animations.remove(&id);
                if !settled && values.keys().any(|key| key.starts_with("animation"))
                    && let Ok(mut track) = Playback::new_in(
                        doc,
                        &id,
                        values.clone(),
                        values.clone(),
                        clock,
                        viewport,
                    )
                {
                    if let Some(&i) = layout.by_node.get(&id) {
                        let [_, _, w, h] = layout.boxes[i].rect;
                        track.measure([w, h]);
                    }
                    self.animations.insert(id.clone(), track);
                }
            }
            if let Some(old) = previous {
                let track = self.transitions.entry(id.clone()).or_default();
                track.retarget(old, &values, clock);
                if !track.running(clock) {
                    self.transitions.remove(&id);
                }
            }
            self.declarations.insert(id, values);
        }
    }

    fn sample(&mut self, ed: &Editor, clock: f64) {
        let Some((doc, styled, layout)) = &self.basis else {
            return;
        };
        let mut render = (doc.clone(), styled.clone(), layout.clone());
        self.sampled_at = clock;
        self.animating = false;
        if !self.animations.is_empty() || !self.transitions.is_empty() {
            let mut next = doc.as_ref().clone();
            let mut changed = false;
            let ids = self
                .animations
                .keys()
                .chain(self.transitions.keys())
                .collect::<HashSet<_>>();
            for &id in &ids {
                let Some(Node::Element(node)) = next.nodes.get_mut(id) else {
                    continue;
                };
                if let Some(track) = self.animations.get(id) {
                    let (styles, running) = track.sample(clock);
                    self.animating |= running;
                    changed |= !styles.is_empty();
                    node.styles
                        .extend(styles.into_iter().filter_map(|(k, v)| v.map(|v| (k.into(), v))));
                }
                if let Some(track) = self.transitions.get(id) {
                    let values = track.values_at(clock);
                    changed |= !values.is_empty();
                    node.styles.extend(
                        values
                            .into_iter()
                            .map(|(key, value)| (key.into(), format!("{value} !important"))),
                    );
                }
            }
            if changed && self.restyle(ed, &next, ids.into_iter().cloned().collect(), &mut render.1, &mut render.2).is_some() {
                render.0 = Arc::new(next);
            } else if changed {
                let viewport = self.viewport(ed);
                let state = self.state();
                let (styled, layout) = sheet_render::lay_out_live_in(&next, &ed.page, viewport, &ed.images, state);
                render = (Arc::new(next), Arc::new(styled), Arc::new(layout));
            }
            // The motion can raise the frame over others, or move it into their flow.
            if changed && self.isolated && self.inline && !stage::keeps_place(ed, &render.1, &self.current) {
                let page = self.run_whole(ed);
                let doc = self.runtime_doc(ed, &page, &self.current);
                let (styled, layout) = sheet_render::lay_out_live_in(&doc, &ed.page, self.viewport(ed), &ed.images, self.state());
                self.basis = Some((Arc::new(doc), Arc::new(styled), Arc::new(layout)));
                return self.sample(ed, clock);
            }
            self.transitions.retain(|_, track| track.running(clock));
        }
        scroll_boxes(&mut render, &self.scroll);
        self.scenes.sync(&render, &self.current, &self.scene_ids, clock, &ed.images);
        self.render = Some(render);
        self.paint_gen = crate::editor::next_frame_gen();
    }

    fn actions(
        &self,
        doc: &Document,
        id: Option<&str>,
        trigger: &Trigger,
        bubble: bool,
    ) -> Vec<Action> {
        let ids = if bubble {
            parent_chain(doc, id, &self.current)
        } else {
            id.into_iter().map(str::to_owned).collect()
        };
        ids.iter()
            .flat_map(|id| doc.interactions(id))
            .filter(|item| &item.trigger == trigger)
            .map(|item| item.action)
            .collect()
    }

    fn field(&self, doc: &Document, id: &str) -> Option<String> {
        let e = doc.element(id)?;
        if e.attributes.contains_key("readonly") || e.attributes.contains_key("disabled") {
            return None;
        }
        if !targets::text_field(e) {
            return None;
        }
        Some(self.attribute(doc, id, "value").unwrap_or_else(|| {
            if e.tag != "textarea" {
                return String::new();
            }
            doc.index()
                .children(id)
                .iter()
                .filter_map(|id| {
                    let Node::Text(node) = doc.nodes.get(id)? else {
                        return None;
                    };
                    Some(node.text.as_str())
                })
                .collect()
        }))
    }

    fn attribute(&self, doc: &Document, id: &str, name: &str) -> Option<String> {
        if let Some(value) = self.attrs.get(id).and_then(|attrs| attrs.get(name)) {
            return value.clone();
        }
        doc.element(id)
            .and_then(|node| node.attributes.get(name))
            .cloned()
    }

    fn set(&mut self, id: NodeId, key: impl Into<String>, value: Option<String>) {
        self.changed.insert(id.clone());
        self.attrs.entry(id).or_default().insert(key.into(), value);
    }

    fn press(&mut self, hit: Option<&str>) {
        let changes = self.render.as_ref().map(|(doc, ..)| Controls::new(doc, &self.current).press(hit)).unwrap_or_default();
        self.change(changes);
    }

    /// Makes a control's changes part of the session.
    fn change(&mut self, changes: Vec<Change>) {
        for change in changes {
            match change {
                // Its closing animation plays first.
                Change::Attribute { id, name, value: Some(_) } if name == "hidden" && self.closes(&id) => { self.leaving.entry(id).or_default(); }
                Change::Attribute { id, name, value } => {
                    if name == "hidden" { self.leaving.remove(&id); }
                    self.set(id, name, value);
                }
                Change::Text { id, text } => { self.changed.insert(id.clone()); self.texts.insert(id, text); }
                Change::Place { trigger, target } => if let Some(styles) = self.beside(&trigger, &target) { self.changed.insert(target.clone()); self.placed.insert(target, styles); },
            }
        }
    }

    fn closes(&self, id: &str) -> bool {
        self.render.as_ref().and_then(|(doc, ..)| doc.element(id))
            .is_some_and(|e| !e.attributes.contains_key("hidden") && e.attributes.contains_key("data-state"))
    }

    /// The styles that put `target`, which was hidden until now, beside `trigger`, or in the
    /// middle of the screen when it is a dialog. One laid out in the design's flow stays there.
    fn beside(&self, trigger: &str, target: &str) -> Option<Vec<(&'static str, String)>> {
        let (doc, _, layout) = self.render.as_ref()?;
        let e = doc.element(target).filter(|e| e.styles.get("position").is_some_and(|p| p.starts_with("absolute")))?;
        let rect = |id: &str| Some(layout.boxes[*layout.by_node.get(id)?].rect);
        let frame = rect(&self.current)?;
        // Layout measures an absolute box from its parent, positioned or not.
        let [bx, by, bw, bh] = parent_chain(doc, Some(target), &self.current).iter().skip(1)
            .find_map(|id| rect(id)).unwrap_or(frame);
        let attr = |name: &str| e.attributes.get(name).map_or("", String::as_str);
        let modal = attr("aria-modal") == "true";
        let [x, y, w, h] = if modal { frame } else { rect(trigger)? };
        let px = |v: f32| format!("{v}px");
        let list = matches!(attr("role"), "listbox" | "menu");
        let align = if list { "start" } else { attr("data-align") };
        let (mut left, mut right, mut top, mut bottom) = ("auto".to_owned(), "auto".to_owned(), "auto".to_owned(), "auto".to_owned());
        let (mut dx, mut dy) = ("0px", "0px");
        let side = if modal { "" } else { attr("data-side") };
        if matches!(side, "left" | "right") {
            if side == "right" { left = px(x + w - bx) } else { right = px(bx + bw - x) }
            match align {
                "center" => { top = px(y + h / 2.0 - by); dy = "-50%"; }
                "end" => bottom = px(by + bh - y - h),
                _ => top = px(y - by),
            }
        } else {
            match side {
                "" => { top = px(y + h / 2.0 - by); dy = "-50%"; }
                "top" => bottom = px(by + bh - y + 4.0),
                _ => top = px(y + h - by + 4.0),
            }
            match align {
                "center" => { left = px(x + w / 2.0 - bx); dx = "-50%"; }
                "end" if !modal => right = px(bx + bw - x - w),
                _ if modal => { left = px(x + w / 2.0 - bx); dx = "-50%"; }
                _ => left = px(x - bx),
            }
        }
        let mut styles = vec![("left", left), ("right", right), ("top", top), ("bottom", bottom), ("translate", format!("{dx} {dy}"))];
        if attr("role") == "listbox" { styles.push(("min-width", px(w))); }
        Some(styles)
    }

    fn can_activate(&self, doc: &Document, id: &str) -> bool {
        parent_chain(doc, Some(id), &self.current).iter().all(|id| {
            self.attribute(doc, id, "disabled").is_none()
                && self.attribute(doc, id, "inert").is_none()
                && self.attribute(doc, id, "hidden").is_none()
                && self.attribute(doc, id, "aria-disabled").as_deref() != Some("true")
                && self.attribute(doc, id, "data-disabled").as_deref() != Some("true")
        })
    }

    fn can_focus(&self, doc: &Document, id: &str) -> bool {
        self.can_activate(doc, id)
            && self.render.as_ref().is_some_and(|(runtime, _, layout)| {
                layout.by_node.contains_key(id) && focusable(runtime, id)
            })
    }

    fn visible_actions(&mut self) -> Vec<Action> {
        if self.scroll_triggers.is_empty() {
            self.visible.clear();
            return Vec::new();
        }
        let Some((doc, styled, layout)) = &self.render else {
            return Vec::new();
        };
        let Some(&frame) = layout.by_node.get(&self.current) else {
            return Vec::new();
        };
        let mut visible = HashSet::new();
        let mut actions = Vec::new();
        let viewport = layout.boxes[frame].rect;
        for id in &self.scroll_triggers {
            let visible_rect = layout.by_node.get(id).and_then(|&index| {
                let mut rect = clipped_rect(layout.boxes[index].rect, viewport)?;
                for parent in parent_chain(doc, Some(id), &self.current).into_iter().skip(1) {
                    let Some(&index) = layout.by_node.get(&parent) else { continue };
                    let box_ = &layout.boxes[index];
                    let style = &styled.nodes[box_.styled].style;
                    let [mut x, mut y, mut w, mut h] = box_.rect;
                    if style.overflow_x == Overflow::Visible {
                        [x, w] = [rect[0], rect[2]];
                    }
                    if style.overflow_y == Overflow::Visible {
                        [y, h] = [rect[1], rect[3]];
                    }
                    rect = clipped_rect(rect, [x, y, w, h])?;
                }
                Some(rect)
            });
            if visible_rect.is_some() {
                if !self.visible.contains(id) {
                    actions.extend(self.actions(doc, Some(id), &Trigger::ScrollInto, false));
                }
                visible.insert(id.clone());
            }
        }
        self.visible = visible;
        actions
    }

    /// None means this axis belongs to the canvas. At the end of a scrollable
    /// list keep consuming the wheel so momentum doesn't pull the frame away.
    fn scroll_container(&mut self, at: &str, movement: [f32; 2]) -> Option<bool> {
        let (doc, styled, layout) = self.basis.as_ref()?;
        let mut consumed = None;
        for id in parent_chain(doc, Some(at), &self.current) {
            let Some(&index) = layout.by_node.get(&id) else {
                continue;
            };
            let container = &layout.boxes[index];
            let style = &styled.nodes[container.styled].style;
            let limits = targets::scroll_limit(layout, index);
            let before = self.scroll.get(&id).copied().unwrap_or([0.0; 2]);
            let mut after = before;
            for (axis, overflow) in [style.overflow_x, style.overflow_y].into_iter().enumerate() {
                if matches!(overflow, Overflow::Scroll) {
                    let limit = limits[axis];
                    if limit > 0. && movement[axis] != 0. { consumed = Some(false); }
                    after[axis] = (before[axis] + movement[axis]).clamp(0., limit);
                }
            }
            if after != before {
                self.scroll.insert(id, after);
                return Some(true);
            }
        }
        consumed
    }
}

impl Editor {
    fn show_prototype(&mut self, play: Box<Prototype>) {
        self.prototype = Some(play);
    }

    fn invalidate_play(&mut self, play: &mut Prototype) {
        if std::mem::take(&mut play.repaint) || !play.isolated { self.canvas_gen += 1; }
    }

    pub(crate) fn editing_camera(&self) -> Option<(PageId, [f32; 2], f32)> {
        if let Some(play) = &self.prototype && !play.inline {
            let origin = &play.original;
            return origin.fitted.then(|| (origin.page.clone(), origin.pan, origin.zoom));
        }
        self.fitted.then(|| (self.page.clone(), self.pan, self.zoom))
    }

    pub(crate) fn start_prototype(&mut self, frame: NodeId, clock: f64) {
        if self.prototype.is_some() || !self.gesture.is_idle() || self.scrub.is_some()
            || frame_for(&self.doc, &frame).as_deref() != Some(frame.as_str())
        {
            return;
        }
        self.stop_motion();
        let mut play = Prototype::new(self, frame);
        let page = sheet_render::page_of(&self.doc, &play.current);
        if page != self.page {
            self.set_play_page(page);
        }
        play.reset_frame(&self.doc, clock);
        play.refresh(self, clock);
        let current = play.current.clone();
        self.invalidate_play(&mut play);
        self.prototype = Some(Box::new(play));
        if self.displayed_rect(&current).is_none() {
            self.stop_prototype();
            return;
        }
        self.fit_prototype();
    }

    fn restore_canvas(&mut self, origin: &CanvasOrigin) {
        let page = origin.page.clone().filter(|id| self.doc.is_page_node(id));
        if page != self.page { self.set_play_page(page); }
        if self.selected != origin.selection {
            self.select(origin.selection.clone().filter(|id| self.doc.nodes.contains_key(id)));
        }
        self.set_camera(origin.pan, origin.zoom);
        self.fitted = origin.fitted;
    }

    pub(crate) fn stop_prototype(&mut self) {
        self.finish_focus();
        if let Some(mut play) = self.prototype.take() {
            self.invalidate_play(&mut play);
            if play.inline { return; }
            self.restore_canvas(&play.original);
        }
    }

    fn maximize_inline(&mut self, clock: f64) {
        let Some(mut play) = self.prototype.take() else { return };
        self.begin_focus(&play.current, true, clock);
        play.original = CanvasOrigin::capture(self, Some(play.current.clone()));
        play.inline = false;
        play.hovered = None;
        play.active = None;
        play.refresh(self, clock);
        self.hovered = None;
        self.invalidate_play(&mut play);
        self.show_prototype(play);
        self.fit_prototype();
    }

    /// The frame can navigate, change devices or open a menu while maximized.
    /// Restore the canvas the user came from while keeping live input values.
    fn return_to_canvas(&mut self, clock: f64) {
        let Some(mut play) = self.prototype.take() else { return };
        if self.page == play.original.page {
            self.begin_focus(&play.current, false, clock);
        } else {
            self.finish_focus();
        }
        self.restore_canvas(&play.original);
        if let Some(frame) = play.original.inline_frame.take()
            && self.layout.by_node.contains_key(&frame)
        {
            self.live_canvas = true;
            play.inline = true;
            play.camera = None;
            play.hovered = None;
            play.active = None;
            play.basis = None;
            if play.current != frame {
                play.current = frame;
                play.reset_frame(&self.doc, clock);
            }
            play.refresh(self, clock);
            self.invalidate_play(&mut play);
            self.show_prototype(play);
        } else {
            self.invalidate_play(&mut play);
        }
    }

    /// Plays `frame` in place of the current one, keeping where Play returns to on exit.
    pub(crate) fn switch_play_frame(&mut self, frame: NodeId, clock: f64) {
        if !self.presenting() || !self.layout.by_node.contains_key(&frame) { return; }
        self.finish_focus();
        let Some(mut play) = self.prototype.take() else { return };
        if play.current != frame {
            play.current = frame;
            play.trail.clear();
            play.reset_frame(&self.doc, clock);
            play.refresh(self, clock);
            self.invalidate_play(&mut play);
        }
        self.show_prototype(play);
        self.fit_prototype();
    }

    pub(crate) fn fit_prototype(&mut self) {
        let Some(play) = &self.prototype else { return };
        let Some([x, y, w, h]) = self.displayed_rect(&play.current) else { return };
        let [_, _, vw, vh] = self.viewport;
        if vw <= 0.0 || vh <= 0.0 {
            return;
        }
        // Fit the whole casing, including asymmetric laptop bases and monitor stands.
        let (top, bottom, side) = (68.0, 28.0, 32.0);
        let rect = [x, y, w, h];
        let [x, y, w, h] = if let Some(device) = self.doc.nodes.get(&play.current).and_then(DeviceFrame::of) {
            device.bounds(rect)
        } else if play.phone_viewport(self).is_some() {
            let pad = 0.06 * w;
            [x - pad, y - pad, w + 2. * pad, h + 2. * pad]
        } else {
            rect
        };
        let (aw, ah) = (vw - side * 2.0, vh - top - bottom);
        let zoom = ((aw / w.max(1.0)).min(ah / h.max(1.0))).clamp(crate::editor::MIN_ZOOM, 1.0);
        if let Some(play) = &mut self.prototype {
            play.camera = None;
        }
        self.set_camera([(vw - w * zoom) * 0.5 - x * zoom, top + (ah - h * zoom) * 0.5 - y * zoom], zoom);
    }

    fn play_hit(&self, play: &Prototype, point: [f32; 2]) -> Option<NodeId> {
        let (_, styled, layout) = play.render.as_ref()?;
        let index = *layout.by_node.get(&play.current)?;
        self.hit_layout(styled, layout, index, point, true)
    }

    fn play_actions(
        &mut self,
        play: &mut Prototype,
        actions: Vec<Action>,
        clock: f64,
        mut tx: Option<&mut Tx>,
    ) {
        for action in actions.into_iter().take(256) {
            match action {
                Action::Navigate { frame, transition } => {
                    if frame != play.current {
                        self.navigate_prototype(play, &frame, transition, clock);
                    }
                }
                Action::Back => {
                    if let Some(frame) = play.trail.pop() {
                        let count = play.trail.len();
                        self.navigate_prototype(play, &frame, Transition::Instant, clock);
                        play.trail.truncate(count);
                    }
                }
                Action::SetAttribute {
                    target,
                    name,
                    value,
                } => play.set(target, name.to_ascii_lowercase(), value),
                Action::SetVariant {
                    instance,
                    prop,
                    value,
                } => {
                    play.set(
                        instance,
                        sheet_model::components::data_attribute(&prop),
                        Some(value),
                    );
                }
                Action::ToggleClass { target, class } => {
                    let old = play
                        .attribute(&self.doc, &target, "class")
                        .unwrap_or_default();
                    let mut names = old.split_ascii_whitespace().collect::<Vec<_>>();
                    if names.contains(&class.as_str()) {
                        names.retain(|name| *name != class);
                    } else {
                        names.push(&class);
                    }
                    play.set(target, "class", Some(names.join(" ")));
                }
                Action::SetVariableMode { mode } => {
                    play.mode = Some(mode);
                    // On an added page the mode is the page's, so it restyles every frame there.
                    if let Some(page) = self.doc.nodes.get(&play.current).and_then(Node::parent_id) {
                        play.changed.insert(page.to_owned());
                    }
                }
                Action::PlayAnimation { target, name } => {
                    play.declarations.remove(&target);
                    play.changed.insert(target.clone());
                    play.animation_names.insert(target, name);
                }
                Action::OpenUrl { url } if web_url(&url) => {
                    if let Some(tx) = tx.as_deref_mut()
                        && let Err(error) = tx.open_url(&url)
                    {
                        self.status = Some(error.to_string());
                    }
                }
                Action::OpenUrl { .. } => {}
                Action::ScrollTo { target } => {
                    if let Some((doc, styled, layout)) = play.render.as_ref()
                        && let Some(&index) = layout.by_node.get(&target)
                    {
                        let [x, y, ..] = layout.boxes[index].rect;
                        let movement = parent_chain(doc, Some(&target), &play.current).into_iter().skip(1)
                            .find_map(|id| {
                                let box_ = &layout.boxes[*layout.by_node.get(&id)?];
                                let style = &styled.nodes[box_.styled].style;
                                (style.overflow_x == Overflow::Scroll || style.overflow_y == Overflow::Scroll)
                                    .then_some((id, [x - box_.rect[0], y - box_.rect[1]]))
                            });
                        if let Some((container, movement)) = movement {
                            play.scroll_container(&container, movement);
                        }
                    }
                }
            }
        }
    }

    fn navigate_prototype(
        &mut self,
        play: &mut Prototype,
        to: &str,
        transition: Transition,
        clock: f64,
    ) -> bool {
        if frame_for(&self.doc, to).as_deref() != Some(to) {
            return false;
        }
        let previous_page = self.page.clone();
        let previous_selection = self.selected.clone();
        let fitted = self.fitted;
        let page = sheet_render::page_of(&self.doc, to);
        let same_page = page == previous_page;
        if !same_page {
            self.set_play_page(page);
        }
        if !self.layout.by_node.contains_key(to) {
            if !same_page {
                self.set_play_page(previous_page);
                self.select(previous_selection);
                self.fitted = fitted;
            }
            return false;
        }
        // Follow an entered frame through navigation. A timer on a frame
        // activated by hover alone must not take the wheel from the canvas.
        if play.inline && play.entered.as_ref() == Some(&play.current) {
            play.entered = Some(to.into());
        }
        play.trail.push(std::mem::replace(&mut play.current, to.into()));
        play.reset_frame(&self.doc, clock);
        play.refresh(self, clock);
        let [x, y, w, h] = play.render.as_ref()
            .and_then(|(_, _, layout)| layout.by_node.get(to).map(|&i| layout.boxes[i].rect))
            .unwrap_or_else(|| self.layout.boxes[self.layout.by_node[to]].rect);
        let dest = [
            (self.viewport[2] - w * self.zoom) * 0.5 - x * self.zoom,
            (self.viewport[3] - h * self.zoom) * 0.5 - y * self.zoom,
        ];
        if play.inline && same_page && clipped_rect([x, y, w, h], [
            -self.pan[0] / self.zoom, -self.pan[1] / self.zoom,
            self.viewport[2] / self.zoom, self.viewport[3] / self.zoom,
        ]).is_some() {
            play.camera = None;
        } else if same_page && !self.agent_motion.reduced.get() && matches!(transition, Transition::Slide | Transition::Push) {
            play.camera = Some(Camera {
                from: self.pan,
                to: dest,
                start: clock,
            });
        } else {
            self.set_camera(dest, self.zoom);
            play.camera = None;
        }
        true
    }

    fn play_focus(
        &mut self,
        play: &mut Prototype,
        id: Option<NodeId>,
        keyboard: bool,
        tx: &mut Tx,
    ) {
        if play.focused == id && play.key_focus == keyboard {
            return;
        }
        let mut actions = play.actions(&self.doc, play.focused.as_deref(), &Trigger::Blur, false);
        actions.extend(play.actions(&self.doc, id.as_deref(), &Trigger::Focus, false));
        play.focused = id;
        play.key_focus = keyboard;
        self.play_actions(play, actions, tx.clock(), Some(tx));
    }

    pub(crate) fn prototype_hover(&mut self, point: Option<[f32; 2]>, tx: &mut Tx) {
        let Some(mut play) = self.prototype.take() else {
            return;
        };
        let hit = point.and_then(|point| self.play_hit(&play, point));
        if hit != play.hovered {
            let previous = parent_chain(&self.doc, play.hovered.as_deref(), &play.current);
            let next = parent_chain(&self.doc, hit.as_deref(), &play.current);
            let mut actions = Vec::new();
            let mut changed = Vec::new();
            for id in previous.iter().filter(|id| !next.contains(id)) {
                actions.extend(play.actions(&self.doc, Some(id), &Trigger::HoverOut, false));
                changed.push(id.clone());
            }
            for id in next.iter().rev().filter(|id| !previous.contains(id)) {
                actions.extend(play.actions(&self.doc, Some(id), &Trigger::HoverIn, false));
                changed.push(id.clone());
            }
            let opened = play.render.as_ref().filter(|_| !play.hovers.is_empty())
                .map(|(doc, ..)| Controls::new(doc, &play.current).hover(&play.hovers, hit.as_deref())).unwrap_or_default();
            let still = opened.is_empty();
            play.change(opened);
            play.hovered = hit;
            let painted = if still && actions.is_empty() && let Some(painted) = play.update_hover(self, changed.into_iter(), tx.clock()) {
                painted
            } else {
                self.play_actions(&mut play, actions, tx.clock(), Some(tx));
                play.refresh(self, tx.clock());
                true
            };
            if painted {
                self.invalidate_play(&mut play);
            } else if !play.inline {
                tx.live_only();
            }
        } else {
            tx.live_only();
        }
        self.show_prototype(play);
    }

    pub(crate) fn prototype_drag(&mut self, point: [f32; 2], drag: &Drag, tx: &mut Tx) {
        if self.prototype.as_ref().is_some_and(|play| play.scenes.any()) {
            let hit = self.prototype.as_ref().filter(|_| drag.phase == Phase::Down).and_then(|play| self.play_hit(play, point));
            // Preserve ordinary Press, Release and Click actions on a scene or its parent.
            if let Some(play) = self.prototype.as_mut() && play.scenes.drag(hit.as_deref(), drag) && drag.phase == Phase::Move {
                tx.live_only();
                return;
            }
        }
        if drag.phase != Phase::Down && self.move_touch(point, drag, tx) { return; }
        if drag.phase == Phase::Move {
            self.prototype_hover(Some(point), tx);
            return;
        }
        let Some(mut play) = self.prototype.take() else {
            return;
        };
        let mut hit = self.play_hit(&play, point);
        if matches!(
            hit.as_deref().and_then(|id| self.doc.nodes.get(id)),
            Some(Node::Text(_))
        ) {
            hit = hit
                .as_deref()
                .and_then(|id| self.doc.nodes.get(id))
                .and_then(Node::parent_id)
                .map(str::to_owned);
        }
        if drag.cancelled() {
            play.active = None;
            play.refresh(self, tx.clock());
            self.invalidate_play(&mut play);
            self.show_prototype(play);
            return;
        }
        let kind = if drag.phase == Phase::Down {
            Trigger::Press
        } else {
            Trigger::Release
        };
        let mut actions = play.actions(&self.doc, hit.as_deref(), &kind, true);
        if drag.phase == Phase::Down {
            tx.blur();
            play.active = hit.clone();
            play.start_touch(self, hit.as_deref(), point, tx.clock());
            let focus = parent_chain(&self.doc, hit.as_deref(), &play.current)
                .into_iter()
                .find(|id| play.can_focus(&self.doc, id));
            self.play_focus(&mut play, focus, false, tx);
        } else {
            let same = hit.is_some() && (play.active == hit || play.same_mobile_control(self, hit.as_deref()));
            play.active = None;
            // A dialog that is the whole frame comes back once it has been closed.
            if hit.is_none() && drag.dx.hypot(drag.dy) <= 6.0 {
                let frame = play.current.clone();
                if play.attrs.get(&frame).is_some_and(|attrs| attrs.get("hidden").is_some_and(Option::is_some)) { play.set(frame, "hidden", None); }
                else { play.press(None); }
            }
            if same && drag.dx.hypot(drag.dy) <= 6.0
                && hit.as_deref().is_some_and(|id| play.can_activate(&self.doc, id))
            {
                let click = play.actions(&self.doc, hit.as_deref(), &Trigger::Click, true);
                if click.is_empty() {
                    if let Some(id) = hit.as_deref() {
                        self.activate_control(&mut play, id, tx);
                        if !play.inline && !parent_chain(&self.doc, Some(id), &play.current)
                            .iter()
                            .any(|id| play.can_focus(&self.doc, id))
                        {
                            let timeout = Duration::from_millis(580);
                            play.hotspots_until = Some(tx.clock() + timeout.as_secs_f64());
                            tx.wake_after(timeout);
                        }
                    }
                }
                actions.extend(click);
            }
        }
        self.play_actions(&mut play, actions, tx.clock(), Some(tx));
        play.refresh(self, tx.clock());
        self.invalidate_play(&mut play);
        self.show_prototype(play);
    }

    fn activate_control(&self, play: &mut Prototype, hit: &str, tx: &mut Tx) {
        let label = play.labelled_input(hit);
        for id in parent_chain(&self.doc, Some(label.as_deref().unwrap_or(hit)), &play.current) {
            let Some(node) = self.doc.element(&id) else {
                continue;
            };
            if !play.can_activate(&self.doc, &id) {
                return;
            }
            if targets::toggle(node) {
                let checked = play.attribute(&self.doc, &id, "checked").is_some();
                crate::widgets::tick(tx);
                if node
                    .attributes
                    .get("type")
                    .is_some_and(|kind| kind == "radio")
                {
                    if let Some(name) = node.attributes.get("name") {
                        for other in tree_ids(&self.doc, &play.current) {
                            if self.doc.element(&other).is_some_and(|e| {
                                e.tag == "input"
                                    && e.attributes.get("type").is_some_and(|t| t == "radio")
                                    && e.attributes.get("name") == Some(name)
                            }) {
                                play.set(other, "checked", None);
                            }
                        }
                    }
                    play.set(id, "checked", Some(String::new()));
                } else {
                    play.set(id, "checked", (!checked).then(String::new));
                }
                return;
            }
            if let Some(url) = targets::link(node) {
                let _ = tx.open_url(url);
                return;
            }
        }
        play.press(Some(hit));
    }

    pub(crate) fn prototype_wheel(&mut self, at: [f32; 2], movement: [f32; 2], clock: f64) -> bool {
        let Some(mut play) = self.prototype.take() else {
            return false;
        };
        play.momentum = None;
        let hit = self.play_hit(&play, at);
        if hit.as_ref().is_some_and(|id| play.scenes.wheel(id, movement[1] * self.zoom)) {
            self.show_prototype(play);
            return true; // The scene consumed the wheel. Do not pan the canvas too.
        }
        let scrolled = hit.and_then(|hit| play.scroll_container(&hit, movement));
        if scrolled == Some(true) {
            self.after_scroll(&mut play, clock);
            self.invalidate_play(&mut play);
        }
        self.show_prototype(play);
        scrolled.is_some()
    }

    pub(crate) fn prototype_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(mut play) = self.prototype.take() else {
            return false;
        };
        if event.key == Key::Escape {
            self.prototype = Some(play);
            self.return_to_canvas(tx.clock());
            return true;
        }
        if event.key == Key::Tab {
            let frame = play.current.clone();
            let actions = play.actions(&self.doc, play.focused.as_deref(), &Trigger::KeyDown { key: "Tab".into() }, true);
            self.play_actions(&mut play, actions, tx.clock(), Some(tx));
            play.refresh(self, tx.clock());
            let ids = tree_ids(&self.doc, &play.current)
                .into_iter()
                .filter(|id| play.can_focus(&self.doc, id))
                .collect::<Vec<_>>();
            let current = play
                .focused
                .as_ref()
                .and_then(|id| ids.iter().position(|item| item == id));
            let next = if ids.is_empty() {
                None
            } else if event.mods.shift {
                Some(current.map_or(ids.len() - 1, |i| (i + ids.len() - 1) % ids.len()))
            } else {
                Some(current.map_or(0, |i| (i + 1) % ids.len()))
            };
            if frame == play.current {
                self.play_focus(&mut play, next.and_then(|i| ids.get(i)).cloned(), true, tx);
            }
        } else if let Some(id) = play.focused.clone().filter(|id| play.can_activate(&self.doc, id)) {
            let named = match &event.key {
                Key::Text(text) => text.as_str(),
                Key::Enter => "Enter",
                Key::Backspace => "Backspace",
                Key::Delete => "Delete",
                Key::Left => "ArrowLeft",
                Key::Right => "ArrowRight",
                Key::Up => "ArrowUp",
                Key::Down => "ArrowDown",
                Key::Home => "Home",
                Key::End => "End",
                _ => "",
            };
            let mut actions = play.actions(
                &self.doc,
                Some(&id),
                &Trigger::KeyDown { key: named.into() },
                true,
            );
            if play.range_key(&id, &event.key) {
                crate::widgets::tick(tx);
            } else if let Some(value) = play.field(&self.doc, &id) {
                let multiline = self.doc.element(&id).is_some_and(|e| e.tag == "textarea");
                let edit = play.fields.entry(id.clone()).or_insert_with(|| {
                    let mut edit = rune::TextEdit::new(&value);
                    edit.set_single_line(!multiline);
                    edit.set_return_inserts_newline(multiline);
                    edit
                });
                if edit.text != value {
                    edit.replace_text(&value);
                }
                if edit.text.len() < 64 * 1024 || !matches!(event.key, Key::Text(_)) {
                    edit.key(event, None);
                }
                let text = edit.text.clone();
                let found = play.render.as_ref().filter(|_| text != value)
                    .map(|(doc, ..)| Controls::new(doc, &play.current).search(&id, &text)).unwrap_or_default();
                play.change(found);
                play.set(id, "value", Some(text));
            } else if named == "Enter" || named == " " {
                let click = play.actions(&self.doc, Some(&id), &Trigger::Click, true);
                if click.is_empty() {
                    self.activate_control(&mut play, &id, tx);
                }
                actions.extend(click);
            }
            self.play_actions(&mut play, actions, tx.clock(), Some(tx));
        }
        play.refresh(self, tx.clock());
        self.invalidate_play(&mut play);
        self.show_prototype(play);
        true
    }

    pub(crate) fn step_prototype(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let Some(mut play) = self.prototype.take() else {
            return false;
        };
        if frame_for(&self.doc, &play.current).as_deref() != Some(play.current.as_str())
            || (play.inline && !self.layout.by_node.contains_key(&play.current))
        {
            self.prototype = Some(play);
            self.stop_prototype();
            return true;
        }
        let mut changed = false;
        if let Some(until) = play.hotspots_until {
            if until <= clock {
                play.hotspots_until = None;
                changed = true;
            } else {
                tx.wake_after(Duration::from_secs_f64(until - clock));
            }
        }
        if let Some(camera) = &play.camera {
            let p = ((clock - camera.start) / 0.22).clamp(0.0, 1.0) as f32;
            let t = 1.0 - (1.0 - p).powi(3);
            self.set_camera(
                [
                    camera.from[0] + (camera.to[0] - camera.from[0]) * t,
                    camera.from[1] + (camera.to[1] - camera.from[1]) * t,
                ],
                self.zoom,
            );
            if p == 1.0 {
                play.camera = None;
            } else {
                tx.wake_after(Duration::ZERO);
            }
            changed = true;
        }
        if play.revision != self.revision() || play.canvas_version != self.version {
            play.momentum = None;
            play.touch = None;
            play.refresh(self, clock);
            changed = true;
        }
        changed |= self.step_momentum(&mut play, clock, tx);
        let mut rebuild = play.leaving.values().flatten().any(|at| *at <= clock);
        let previous_frame = play.current.clone();
        for action in play.visible_actions() {
            self.play_actions(&mut play, vec![action], clock, Some(tx));
            rebuild = true;
            if play.current != previous_frame {
                break;
            }
        }
        if play.current == previous_frame {
            let mut queued = Vec::new();
            play.timers.retain(|(at, node, id, delay)| {
                let Some(item) = self.doc.interactions(node).into_iter().find(|item| {
                    &item.id == id && matches!(item.trigger, Trigger::AfterDelay { ms } if ms == *delay)
                }) else { return false };
                if *at <= clock {
                    queued.push((*at, item.action));
                    false
                } else {
                    tx.wake_after(Duration::from_secs_f64(*at - clock));
                    true
                }
            });
            queued.sort_by(|(a, _), (b, _)| a.total_cmp(b));
            for (_, action) in queued {
                self.play_actions(&mut play, vec![action], clock, Some(tx));
                rebuild = true;
                if play.current != previous_frame {
                    break;
                }
            }
        }
        if rebuild {
            play.refresh(self, clock);
            changed = true;
        } else if play.sampled_at != clock && (!play.transitions.is_empty() || play.animating) {
            play.sample(self, clock);
            changed = true;
        }
        play.scenes.step(clock, tx, self.agent_motion.reduced.get());
        if let Some(delay) = play.transitions.values().filter_map(|track| track.next_wake(clock)).min() {
            tx.wake_after(delay);
        }
        if let Some(at) = play.leaving.values().flatten().copied().reduce(f64::min) {
            tx.wake_after(Duration::from_secs_f64((at - clock).max(0.0)));
        }
        if play.animating {
            for track in play.animations.values() {
                let (_, running) = track.sample(clock);
                if running {
                    tx.wake_after(track.next_wake(clock));
                }
            }
        }
        if changed {
            self.invalidate_play(&mut play);
        }
        self.show_prototype(play);
        changed
    }
}

fn clipped_rect(rect: [f32; 4], clip: [f32; 4]) -> Option<[f32; 4]> {
    let left = rect[0].max(clip[0]);
    let top = rect[1].max(clip[1]);
    let right = (rect[0] + rect[2]).min(clip[0] + clip[2]);
    let bottom = (rect[1] + rect[3]).min(clip[1] + clip[3]);
    (left < right && top < bottom).then_some([left, top, right - left, bottom - top])
}


/// While playing, the brief outline of what can be clicked after a click that hit nothing.
pub(crate) fn outline(t: &crate::theme::Theme, ed: &Editor, mut layer: rune::El) -> rune::El {
    use rune::el;
    let Some(play) = &ed.prototype else {
        return layer;
    };
    if play.hotspots_until.is_none() {
        return layer;
    }
    let id = &play.current;
    let Some(frame) = ed.displayed_rect(id) else {
        return layer;
    };
    for hotspot in tree_ids(&ed.doc, id)
        .into_iter()
        .filter(|id| focusable(&ed.doc, id))
    {
        if let Some([x, y, w, h]) = ed
            .displayed_rect(&hotspot)
            .and_then(|rect| clipped_rect(rect, frame))
        {
            layer = layer.child(
                el().absolute(x * ed.zoom, y * ed.zoom)
                    .size(w * ed.zoom, h * ed.zoom)
                    .radius(4.0)
                    .border(2.0, t.selection),
            );
        }
    }
    layer
}

#[derive(Clone, Copy)]
enum BrowserPlay {
    Html,
    Compare,
}

#[cfg(target_arch = "wasm32")]
impl App {
    fn prototype_browser(&mut self, _frame: &str, _mode: BrowserPlay, _tx: &mut Tx) {
        if let Some(ed) = self.editor_mut() {
            ed.status = Some("Open this design in Sheet on the desktop to play it as a web page.".into());
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl App {
    fn prototype_browser(&mut self, frame: &str, mode: BrowserPlay, tx: &mut Tx) {
        let result = (|| {
            let ed = self
                .editor()
                .ok_or_else(|| "Open a design to play it.".to_owned())?;
            let addr = self
                .server
                .as_ref()
                .map_err(|e| format!("The preview server is unavailable. {e}"))?;
            let dir = self
                .prefs_file
                .as_deref()
                .and_then(std::path::Path::parent)
                .ok_or_else(|| "Save the design to open its browser preview.".to_owned())?;
            let mut url = sheet_server::play::url(
                *addr,
                dir,
                &ed.design.id,
                frame,
            )?;
            url.push_str(match mode {
                BrowserPlay::Html => "",
                BrowserPlay::Compare => "/compare",
            });
            if let Some(device) = ed.screen_device(frame) {
                url.push_str("?device=");
                url.push_str(device.key());
            }
            tx.open_url(&url).map_err(|error| error.to_string())
        })();
        if let Err(error) = result
            && let Some(ed) = self.editor_mut()
        {
            ed.status = Some(error);
        }
    }
}

impl App {
    pub(crate) fn toggle_play(&mut self, tx: &mut Tx) {
        if self.settings.is_some() { return; }
        let clock = tx.clock();
        tx.wake_after(Duration::ZERO);
        self.with_editor(|ed, db| {
            if ed.presenting() {
                ed.return_to_canvas(clock);
                tx.blur();
                return;
            }
            if ed.prototype.is_some() {
                ed.maximize_inline(clock);
                tx.blur();
                return;
            }
            if ed.play_frame().is_none() {
                ed.status = Some("Select one interactive layer or frame to play.".into());
                return;
            }
            ed.commit_canvas_text(db);
            if ed.canvas_text.is_none() && let Some(frame) = ed.play_frame() {
                ed.begin_focus(&frame, true, clock);
                ed.start_prototype(frame, clock);
                tx.blur();
            }
        });
    }
}

/// Play controls over the canvas, with the available screen sizes in a centred capsule.
pub(crate) fn play_bar(t: &crate::theme::Theme, ed: &Editor) -> rune::El {
    use crate::theme::{mo, ty};
    use crate::widgets::{Felt, chrome_glass, icon_button, label};
    use rune::{Color, El, col, el, row};
    let Some(play) = &ed.prototype else {
        return el();
    };
    let enter = |e: El| {
        e.transition(rune::Transition::offset(0.0, -6.0).combined(rune::Transition::opacity()))
            .transition_motion(mo::ENTER, mo::EXIT)
    };
    // The glass sits under each button (first child), so the button is its child.
    let glass_button = |b: El| chrome_glass(t, el().size(32.0, 32.0).radius(10.0).continuous_corners(), 10.0).child(b.size(32.0, 32.0).radius(10.0).continuous_corners());
    let exit = enter(glass_button(
        icon_button(t, "prototype/stop", "arrows-collapse", tr!("Return to canvas · Esc"))
            .label(tr!("Return to canvas"))
            .on_press(App::toggle_play),
    ));
    // Leave the top left clear for the native window controls on Mac.
    let exit = if cfg!(target_os = "macos") {
        exit.pin(None, Some(16.), Some(56.), None)
    } else {
        exit.pin(Some(16.), Some(16.), None, None)
    };
    let devices = ed.play_devices();
    let current = ed.screen_device(&play.current);
    let frame = play.current.clone();
    let previews = enter(glass_button(icon_button(t, "prototype/options", "more", tr!("Browser previews"))
        .on_press(move |s: &mut App| {
            let frame = frame.clone();
            s.open_menu(crate::menu::Menu::new("prototype/options", move |s, item, tx| {
                let mode = match item {
                    "browser" => BrowserPlay::Html,
                    "compare" => BrowserPlay::Compare,
                    _ => return,
                };
                s.prototype_browser(&frame, mode, tx);
            })
            .item(crate::menu::Item::new("browser", tr!("Open in browser")).icon(&solid::EXTERNAL_LINK))
            .item(crate::menu::Item::new("compare", tr!("Compare")).icon(&solid::SPLIT_VIEW)));
        })))
        .pin(None, Some(16.0), Some(16.0), None);
    let mut bar = el().w_full().h_full().child(exit).child(previews);
    if play.scenes.any() {
        let hint = chrome_glass(t, row().h(28.).px(12.).radius(10.).items_center(), 10.)
            .child(label(tr!("Drag to orbit · Scroll to zoom"), ty::SM, t.ink));
        bar = bar.child(col().pin(Some(0.), None, Some(0.), Some(16.)).items_center().child(hint));
    }
    if devices.len() > 1 {
        let mut capsule = chrome_glass(t, row().key("prototype/device").h(32.0).padding(3.0).gap(2.0).radius(10.0).continuous_corners().items_center(), 10.0)
            .animated_changes();
        for (device, frame) in devices {
            let on = Some(device) == current;
            capsule = capsule.child(
                row().key(format!("prototype/device/{}", device.key())).h(26.0).px(12.0).radius(7.0).continuous_corners().items_center()
                    .fill(if on { t.card } else { Color::TRANSPARENT })
                    .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, color: Color::BLACK.alpha(if on { 0.12 } else { 0.0 }), inset: false })
                    .hover(if on { t.card } else { t.hover })
                    .focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
                    .label(device.label())
                    .child(label(device.label(), ty::SM, if on { t.ink } else { t.muted_fg }))
                    .on_press(move |s: &mut App, tx: &mut Tx| {
                        if let Some(ed) = s.editor_mut() {
                            ed.switch_play_frame(frame.clone(), tx.clock());
                        }
                    }),
            );
        }
        bar = bar.child(col().pin(Some(0.0), Some(16.0), Some(0.0), None).items_center().child(enter(capsule)));
    }
    bar.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
}
