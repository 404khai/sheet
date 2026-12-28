use std::collections::{BTreeMap, HashMap, HashSet};

use sheet_css::cascade::{DynamicState, LiveInput};
use sheet_css::style::{Display, Overflow};
use sheet_model::{ElementNode, NodeId};

use super::{Device, Editor, Playback, Prototype, focusable, frame_for, parent_chain, phone_size, tree_ids, web_url};

#[derive(Default)]
pub(crate) struct Targets {
    version: u64,
    playable: HashMap<NodeId, bool>,
    any: Option<bool>,
    interactive: Option<bool>,
    dynamic_css: bool,
    containers: Option<std::rc::Rc<sheet_css::ContainerSizes>>,
    devices: Option<Vec<(Device, NodeId)>>,
}

impl Targets {
    fn sync(&mut self, ed: &Editor) {
        if self.version == ed.version { return; }
        // Most design files contain CSS, but no dynamic selectors or keyframes.
        // Avoid a live cascade for every static frame when opening such a page.
        let dynamic_css = ed.doc.stylesheets.values().flat_map(|s| s.rules.values()).any(|rule| {
            rule.selector.contains(':')
                || rule.conditions.iter().any(|c| matches!(c, sheet_model::Condition::Keyframes { .. }))
        });
        *self = Self { version: ed.version, dynamic_css, ..Default::default() };
    }

    fn containers(&mut self, ed: &Editor) -> std::rc::Rc<sheet_css::ContainerSizes> {
        self.containers.get_or_insert_with(|| sheet_render::container_sizes(&ed.styled, &ed.layout).into()).clone()
    }
}

pub(super) fn text_field(e: &ElementNode) -> bool {
    e.tag == "textarea"
        || (e.tag == "input"
            && matches!(
                e.attributes.get("type").map(String::as_str).unwrap_or("text"),
                "text" | "search" | "email" | "tel" | "url" | "number" | "password"
            ))
}

pub(super) fn toggle(e: &ElementNode) -> bool {
    e.tag == "input" && matches!(e.attributes.get("type").map(String::as_str), Some("checkbox" | "radio"))
}

pub(super) fn link(e: &ElementNode) -> Option<&str> {
    let href = e.attributes.get("href")?;
    (e.tag == "a" && web_url(href)).then_some(href)
}

pub(super) fn content_extent(layout: &sheet_layout::Layout, index: usize) -> [f32; 2] {
    let container = &layout.boxes[index];
    let [x, y, ..] = container.rect;
    let mut extent = [0_f32; 2];
    for child in &container.children {
        let [cx, cy, cw, ch] = layout.boxes[*child].rect;
        extent[0] = extent[0].max(cx + cw - x);
        extent[1] = extent[1].max(cy + ch - y);
    }
    extent
}

impl Editor {
    /// The mode switch belongs to the page, even with nothing selected.
    pub(crate) fn has_playable_frames(&self) -> bool {
        let mut cache = self.play_targets.borrow_mut();
        cache.sync(self);
        if let Some(any) = cache.any { return any; }
        drop(cache);
        let frames = self.page_frames();
        let any = frames.iter().any(|id| self.is_mobile_screen(id)) || frames.iter().any(|id| self.can_play(id, id));
        self.play_targets.borrow_mut().any = Some(any);
        any
    }

    /// Whether the page opens in Live. A still phone screen can be tried there,
    /// but opens in Design like any other still frame.
    pub(crate) fn opens_live(&self) -> bool {
        let mut cache = self.play_targets.borrow_mut();
        cache.sync(self);
        if let Some(value) = cache.interactive { return value; }
        let (dynamic_css, containers) = (cache.dynamic_css, cache.containers(self));
        drop(cache);
        let value = self.page_frames().iter().any(|id| {
            if self.is_mobile_screen(id) { self.playable_selection(id, id, dynamic_css, &containers) } else { self.can_play(id, id) }
        });
        self.play_targets.borrow_mut().interactive = Some(value);
        value
    }

    /// A frame in a phone or tablet casing, or one of a phone's shape. These are
    /// app screens, so Live is offered before anything in them responds.
    fn is_mobile_screen(&self, frame: &str) -> bool {
        use sheet_model::frames::{DeviceFrame, DeviceKind::*};
        let Some(&i) = self.layout.by_node.get(frame) else { return false };
        let b = &self.layout.boxes[i];
        let style = &self.styled.nodes[b.styled].style;
        if !style.visible || style.opacity <= 0.001 { return false; }
        if let Some(device) = self.doc.nodes.get(frame).and_then(DeviceFrame::of) {
            return !matches!(device.kind, Watch | Ultra | MacBookAir | MacBookPro | IMac | StudioDisplay | Monitor);
        }
        let [_, _, w, h] = b.rect;
        (300. ..=500.).contains(&w) && h >= w * 1.5
    }

    pub(crate) fn play_frame(&self) -> Option<NodeId> {
        if !self.additional_selection.is_empty() || !self.gesture.is_idle() || self.scrub.is_some() {
            return None;
        }
        let selected = self.selected.as_ref()?;
        let frame = frame_for(&self.doc, selected)?;
        if self.doc.nodes.get(&frame)?.parent_id() != self.page.as_deref() {
            return None;
        }
        self.can_play(selected, &frame).then_some(frame)
    }

    pub(super) fn can_play(&self, selected: &str, frame: &str) -> bool {
        let mut cache = self.play_targets.borrow_mut();
        cache.sync(self);
        if let Some(&value) = cache.playable.get(selected) {
            return value;
        }
        let value = (selected == frame && self.is_mobile_screen(frame)) || {
            let containers = cache.containers(self);
            self.playable_selection(selected, frame, cache.dynamic_css, &containers)
        };
        cache.playable.insert(selected.to_owned(), value);
        value
    }

    fn playable_selection(&self, selected: &str, frame: &str, dynamic_css: bool, containers: &sheet_css::ContainerSizes) -> bool {
        let Some(&root) = self.layout.by_node.get(frame) else { return false };
        let [_, _, w, h] = self.layout.boxes[root].rect;
        if !(w > 0. && h > 0.) {
            return false;
        }
        let blocked = |id: &str| {
            let Some(node) = self.styled.by_id.get(id).map(|&i| &self.styled.nodes[i]) else { return true };
            !node.style.visible || node.style.opacity <= 0.001
                || node.style.display == Display::None
                || ["disabled", "hidden", "inert"].iter().any(|name| node.attributes.contains_key(*name))
        };
        let path = parent_chain(&self.doc, Some(selected), frame);
        if path.iter().any(|id| blocked(id)) {
            return false;
        }
        let mut scope = HashSet::new();
        let mut stack = vec![selected];
        while let Some(id) = stack.pop() {
            if blocked(id) { continue; }
            if let Some(&i) = self.layout.by_node.get(id) {
                let b = &self.layout.boxes[i];
                let style = &self.styled.nodes[b.styled].style;
                let phone = id == frame && self.screen_device(frame) == Some(Device::Phone);
                if phone || style.overflow_x == Overflow::Scroll || style.overflow_y == Overflow::Scroll {
                    let [width, height] = content_extent(&self.layout, i);
                    if (phone && height > h.min(phone_size(&self.doc, frame, w).1)) || (!phone &&
                        ((style.overflow_x == Overflow::Scroll && width > b.rect[2])
                        || (style.overflow_y == Overflow::Scroll && height > b.rect[3]))) {
                        return true;
                    }
                }
                scope.insert(id);
            }
            stack.extend(self.index.children(id).iter().map(String::as_str));
        }
        scope.extend(path.iter().map(String::as_str).filter(|id| self.layout.by_node.contains_key(*id)));
        if scope.iter().any(|&id| self.doc.element(id).is_some_and(|e| {
            e.attributes.get(sheet_model::three::ATTRIBUTE).is_some_and(|s| sheet_model::three::Scene::parse(s).is_ok())
                || (text_field(e) && !e.attributes.contains_key("readonly") && focusable(&self.doc, id))
                || sheet_model::controls::Input::of(&e.tag, &e.attributes).is_some()
                || link(e).is_some() || sheet_model::controls::is_control(e)
                || !self.doc.interactions(id).is_empty()
        })) {
            return true;
        }
        if !dynamic_css {
            return false;
        }
        let play = Prototype::new(self, frame.to_owned());
        // Only this frame answers, whatever else the page holds.
        let doc = &play.runtime_doc(self, &super::stage::project(self, frame), frame);
        let env = sheet_css::Env { viewport: play.viewport(self) };
        let roots = doc.visible_roots(&self.page);
        let ids = tree_ids(doc, frame).into_iter().collect();
        let rest = sheet_css::StyledTree::live_styles(doc, &roots, env, containers, DynamicState::default(), &ids);
        let animated = |id: &str, values: &BTreeMap<String, String>| {
            values.keys().any(|k| k.starts_with("animation"))
                && Playback::new_in(doc, id, values.clone(), values.clone(), 0., env.viewport).is_ok()
        };
        if scope.iter().any(|&id| rest.declarations.get(id).is_some_and(|values| animated(id, values))) {
            return true;
        }
        for (source, inputs) in &rest.inputs {
            let source = if source.is_empty() { frame } else { source.as_str() };
            if !scope.contains(source) { continue; }
            let focus_in = || {
                if focusable(doc, source) { return Some(source); }
                scope.iter().copied().find(|&id| {
                    focusable(doc, id) && !parent_chain(doc, Some(id), source).is_empty()
                })
            };
            for (input, subjects) in inputs {
                let mut state = DynamicState::default();
                match input {
                    LiveInput::Hover => state.hovered = Some(source),
                    LiveInput::Active => state.active = Some(source),
                    LiveInput::FocusWithin => {
                        state.focus = focus_in();
                        if state.focus.is_none() { continue; }
                    }
                    LiveInput::Focus | LiveInput::FocusVisible => {
                        if !focusable(doc, source) { continue; }
                        state.focus = Some(source);
                        state.focus_visible = *input == LiveInput::FocusVisible;
                    }
                }
                let targets = subjects.iter().flat_map(|id| tree_ids(doc, if id.is_empty() { frame } else { id })).collect();
                let responds = |state| {
                    let changed = sheet_css::StyledTree::live_styles(doc, &roots, env, containers, state, &targets);
                    targets.iter().any(|id| {
                        let (Some(&i), Some(&j)) = (rest.tree.by_id.get(id), changed.tree.by_id.get(id)) else { return false };
                        rest.tree.nodes[i].style != changed.tree.nodes[j].style
                            || (rest.declarations.get(id) != changed.declarations.get(id)
                                && changed.declarations.get(id).is_some_and(|values| animated(id, values)))
                    })
                };
                if responds(state) { return true; }
                let over = DynamicState { hovered: Some(source), focus: state.focus.or_else(focus_in), ..Default::default() };
                if responds(DynamicState { active: Some(source), ..over })
                    || (over.focus.is_some() && (responds(over) || responds(DynamicState { focus_visible: true, ..over })))
                {
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn play_devices(&self) -> Vec<(Device, NodeId)> {
        let cache = self.play_targets.borrow();
        if cache.version == self.version && let Some(devices) = &cache.devices {
            return devices.clone();
        }
        drop(cache);
        let mut found = Vec::new();
        for id in &self.page_frames() {
            let Some(device) = self.screen_device(id) else { continue };
            if !found.iter().any(|(d, _)| *d == device) && self.can_play(id, id) {
                found.push((device, id.clone()));
            }
        }
        found.sort_by_key(|(device, _)| *device);
        self.play_targets.borrow_mut().devices = Some(found.clone());
        found
    }

    pub(super) fn screen_device(&self, id: &str) -> Option<Device> {
        let [_, _, w, h] = self.layout.boxes[*self.layout.by_node.get(id)?].rect;
        if let Some(device) = self.doc.nodes.get(id).and_then(sheet_model::frames::DeviceFrame::of) {
            use sheet_model::frames::DeviceKind::*;
            return match device.kind {
                IPad | IPadMini | PixelTablet | Surface => Some(Device::Tablet),
                MacBookAir | MacBookPro | IMac | StudioDisplay | Monitor => Some(Device::Desktop),
                Watch | Ultra => None,
                _ => Some(Device::Phone),
            };
        }
        Device::of(w, h)
    }
}
