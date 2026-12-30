use std::collections::{BTreeMap, HashMap, HashSet};

use sheet_css::cascade::{DynamicState, LiveInput};
use sheet_css::style::{Display, Overflow};
use sheet_css::StyledTree;
use sheet_layout::Layout;
use sheet_model::{Document, ElementNode, NodeId};

use super::{Device, Editor, Frame, Playback, Prototype, focusable, frame_for, parent_chain, phone_size, tree_ids, web_url};

#[derive(Default)]
pub(crate) struct Targets {
    version: u64,
    /// Live and maximized playback use different viewports, so media queries can differ.
    live: HashMap<NodeId, bool>,
    maximized: HashMap<NodeId, bool>,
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
            rule.conditions.iter().any(|c| matches!(c, sheet_model::Condition::Keyframes { .. }))
                || (rule.selector.contains(':') && sheet_css::selector::parse_element_list(&rule.selector)
                    .is_some_and(|selectors| selectors.iter().any(|selector| selector.uses_input())))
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

/// How far a container's content can scroll on each axis.
pub(super) fn scroll_limit(layout: &sheet_layout::Layout, index: usize) -> [f32; 2] {
    let [_, _, w, h] = layout.boxes[index].rect;
    let [width, height] = content_extent(layout, index);
    [(width - w).max(0.), (height - h).max(0.)]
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
        let any = self.page_frames().any(|id| self.is_mobile_screen(id)) || self.page_frames().any(|id| self.can_play_live(id, id));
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
        let value = self.page_frames().any(|id| {
            if self.is_mobile_screen(id) { self.playable_selection(self.committed(), id, id, true, dynamic_css, &containers) } else { self.can_play_live(id, id) }
        });
        self.play_targets.borrow_mut().interactive = Some(value);
        value
    }

    /// A frame in a phone or tablet casing, or one of their shape. These are
    /// app screens, so Live is offered before anything in them responds.
    pub(super) fn is_mobile_screen(&self, frame: &str) -> bool {
        let Some(&i) = self.layout.by_node.get(frame) else { return false };
        let b = &self.layout.boxes[i];
        let style = &self.styled.nodes[b.styled].style;
        if !style.visible || style.opacity <= 0.001 { return false; }
        let [_, _, w, h] = b.rect;
        if !(w > 0. && h > 0.) { return false; }
        if let Some(device) = super::screen_preset(&self.doc, frame, w, h) { return device.is_mobile(); }
        // Live also supports custom portrait tablets between the preset sizes.
        sheet_model::frames::phone_shaped(w, h)
            || Device::of(w, h) == Some(Device::Tablet) && (1.2..=1.7).contains(&(h / w))
    }

    fn committed(&self) -> (&Document, &StyledTree, &Layout) {
        (&self.doc, &self.styled, &self.layout)
    }

    /// The selection's frame, if it can play maximized.
    pub(crate) fn play_frame(&self) -> Option<NodeId> {
        let (selected, frame) = self.selected_frame()?;
        self.can_play(selected, &frame).then_some(frame)
    }

    /// The selection's frame, if it responds in place on the Live canvas.
    pub(super) fn selected_live_frame(&self) -> Option<NodeId> {
        let (selected, frame) = self.selected_frame()?;
        (self.is_mobile_screen(&frame) || self.can_play_live(selected, &frame)).then_some(frame)
    }

    fn selected_frame(&self) -> Option<(&NodeId, NodeId)> {
        if !self.additional_selection.is_empty() || !self.gesture.is_idle() || self.scrub.is_some() {
            return None;
        }
        let selected = self.selected.as_ref()?;
        let frame = frame_for(&self.doc, selected)?;
        if self.doc.nodes.get(&frame)?.parent_id() != self.page.as_deref() {
            return None;
        }
        Some((selected, frame))
    }

    pub(super) fn can_play(&self, selected: &str, frame: &str) -> bool {
        self.can_play_in(selected, frame, false)
    }

    pub(super) fn can_play_live(&self, selected: &str, frame: &str) -> bool {
        self.can_play_in(selected, frame, true)
    }

    fn can_play_in(&self, selected: &str, frame: &str, live: bool) -> bool {
        let mut cache = self.play_targets.borrow_mut();
        cache.sync(self);
        let known = if live { &cache.live } else { &cache.maximized };
        if let Some(&value) = known.get(selected) {
            return value;
        }
        let value = (live && selected == frame && self.is_mobile_screen(frame)) || {
            let containers = cache.containers(self);
            self.playable_selection(self.committed(), selected, frame, live, cache.dynamic_css, &containers)
        };
        let known = if live { &mut cache.live } else { &mut cache.maximized };
        known.insert(selected.to_owned(), value);
        value
    }

    /// Whether input reaches `frame` on the Live canvas. An action can enable or disable
    /// another frame's controls, so a session answers from its own document.
    pub(super) fn responds_live(&self, frame: &str) -> bool {
        let Some(play) = self.prototype.as_ref().filter(|p| p.inline && p.canvas_version == self.version && p.revision == self.revision()) else {
            return self.can_play_live(frame, frame);
        };
        let Some((doc, styled, layout)): Option<&Frame> = play.session_frame(frame) else { return self.can_play_live(frame, frame) };
        if let Some(&value) = play.playable.borrow().get(frame) { return value; }
        let dynamic_css = {
            let mut cache = self.play_targets.borrow_mut();
            cache.sync(self);
            cache.dynamic_css
        };
        let value = self.is_mobile_screen(frame) || {
            let containers = sheet_render::container_sizes(styled, layout);
            self.playable_selection((doc, styled, layout), frame, frame, true, dynamic_css, &containers)
        };
        play.playable.borrow_mut().insert(frame.to_owned(), value);
        value
    }

    #[expect(clippy::too_many_arguments)]
    /// The document can be a session's, which has the same nodes with other attributes.
    fn playable_selection(&self, (doc, styled, layout): (&Document, &StyledTree, &Layout), selected: &str, frame: &str, live: bool, dynamic_css: bool, containers: &sheet_css::ContainerSizes) -> bool {
        let Some(&root) = layout.by_node.get(frame) else { return false };
        let [_, _, w, h] = layout.boxes[root].rect;
        if !(w > 0. && h > 0.) {
            return false;
        }
        let blocked = |id: &str| {
            let Some(node) = styled.by_id.get(id).map(|&i| &styled.nodes[i]) else { return true };
            !node.style.visible || node.style.opacity <= 0.001
                || node.style.display == Display::None
                || ["disabled", "hidden", "inert"].iter().any(|name| node.attributes.contains_key(*name))
                || ["aria-disabled", "data-disabled"].iter().any(|name| node.attributes.get(*name).is_some_and(|v| v == "true"))
        };
        let path = parent_chain(doc, Some(selected), frame);
        if path.iter().any(|id| blocked(id)) {
            return false;
        }
        let mut scope = HashSet::new();
        let mut stack = vec![selected];
        while let Some(id) = stack.pop() {
            if blocked(id) { continue; }
            if let Some(&i) = layout.by_node.get(id) {
                let b = &layout.boxes[i];
                let style = &styled.nodes[b.styled].style;
                let screen = id == frame && self.scrolls_as_screen(frame);
                if screen || style.overflow_x == Overflow::Scroll || style.overflow_y == Overflow::Scroll {
                    let [width, height] = content_extent(layout, i);
                    // Live keeps the authored height. Maximized, a tall screen scrolls in the phone.
                    let maximized_phone = screen && !live && self.screen_device(frame) == Some(Device::Phone);
                    let limit = if maximized_phone {
                        h.min(phone_size(doc, frame, w, h).1)
                    } else { b.rect[3] };
                    if (!maximized_phone && style.overflow_x == Overflow::Scroll && width > b.rect[2])
                        || ((screen || style.overflow_y == Overflow::Scroll) && height > limit) {
                        return true;
                    }
                }
                scope.insert(id);
            }
            stack.extend(self.index.children(id).iter().map(String::as_str));
        }
        scope.extend(path.iter().map(String::as_str).filter(|id| layout.by_node.contains_key(*id)));
        if scope.iter().any(|&id| doc.element(id).is_some_and(|e| {
            e.attributes.get(sheet_model::three::ATTRIBUTE).is_some_and(|s| sheet_model::three::Scene::parse(s).is_ok())
                || (text_field(e) && !e.attributes.contains_key("readonly") && focusable(doc, id))
                || sheet_model::controls::Input::of(&e.tag, &e.attributes).is_some()
                || link(e).is_some() || sheet_model::controls::is_control(e)
                || !doc.interactions(id).is_empty()
        })) {
            return true;
        }
        if !dynamic_css {
            return false;
        }
        let mut play = Prototype::new(self, frame.to_owned());
        play.inline = live;
        // Only this frame answers, whatever else the page holds.
        let viewport = play.viewport(self);
        let alone = std::ptr::eq(doc, &*self.doc).then(|| super::stage::project(self, frame, &[viewport]));
        let doc = alone.as_ref().unwrap_or(doc);
        let runtime = play.phone_viewport(self).map(|_| play.runtime_doc(self, doc, frame));
        let doc = runtime.as_ref().unwrap_or(doc);
        let env = sheet_css::Env { viewport };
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
        for id in self.page_frames() {
            let Some(device) = self.screen_device(id) else { continue };
            if !found.iter().any(|(d, _)| *d == device) && self.can_play(id, id) {
                found.push((device, id.to_owned()));
            }
        }
        found.sort_by_key(|(device, _)| *device);
        self.play_targets.borrow_mut().devices = Some(found.clone());
        found
    }

    pub(super) fn scrolls_as_screen(&self, id: &str) -> bool {
        match self.screen_device(id) {
            Some(Device::Phone) => true,
            Some(Device::Tablet) => self.is_mobile_screen(id),
            _ => false,
        }
    }

    pub(super) fn screen_device(&self, id: &str) -> Option<Device> {
        let [_, _, w, h] = self.layout.boxes[*self.layout.by_node.get(id)?].rect;
        if let Some(device) = super::screen_preset(&self.doc, id, w, h) {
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
