//! Pointer capture inside a mobile frame. Only live state changes, including
//! during a slider drag or a swipe that started on a tappable child.
use std::{sync::Arc, time::Duration};

use rune::{Drag, Key, Phase, Tx};
use sheet_css::style::Direction;
use sheet_model::{Node, NodeId, controls::{Input, RangeInput}, interactions::Trigger};

use sheet_render::form::Tracking;

use super::{Device, Editor, Prototype, parent_chain};

pub(super) enum Touch {
    Adjust { id: NodeId, kind: Input, before: Option<String>, dragged: bool, thumb: Option<Tracking> },
    Scroll { hit: NodeId, last: [f32; 2], time: f64, velocity: [f32; 2], scrolling: bool },
    Tabs { list: NodeId },
}

pub(super) struct Momentum {
    hit: NodeId,
    velocity: [f32; 2],
    time: f64,
}

fn attribute(kind: Input) -> &'static str {
    if kind == Input::Switch { "checked" } else { "value" }
}

fn value_text(value: f64) -> String {
    format!("{value:.12}").trim_end_matches('0').trim_end_matches('.').to_owned()
}

impl Prototype {
    pub(crate) fn tracking_range(&self) -> bool {
        matches!(self.touch, Some(Touch::Adjust { thumb: Some(Tracking::Range(_)), .. }))
    }

    pub(super) fn start_touch(&mut self, ed: &Editor, hit: Option<&str>, point: [f32; 2], time: f64) {
        self.momentum = None;
        self.touch = None;
        let Some(id) = hit else { return };
        let Some((doc, ..)) = &self.render else { return };
        let Some(node) = doc.element(id) else { return };
        if let Some(kind @ (Input::Range | Input::Switch)) = Input::of(&node.tag, &node.attributes) {
            if !self.can_activate(doc, id) { return; }
            let before = node.attributes.get(attribute(kind)).cloned();
            // Only attribute selectors can make a range's submitted value
            // affect CSS. Check once per drag, including escaped selectors.
            let paint_only = kind == Input::Range && !doc.stylesheets.values().flat_map(|s| s.rules.values())
                .any(|rule| rule.selector.contains('[') && (rule.selector.contains('\\') || rule.selector.to_ascii_lowercase().contains("value")));
            let mut thumb = paint_only.then(|| Tracking::Range(rune::Live::new([0.; 2])));
            if kind == Input::Range { self.adjust(id, kind, point, &mut thumb); }
            self.touch = Some(Touch::Adjust { id: id.into(), kind, before, dragged: false, thumb });
        } else if matches!(ed.screen_device(&self.current), Some(Device::Phone | Device::Tablet))
            && !node.attributes.contains_key(sheet_model::three::ATTRIBUTE)
        {
            self.touch = Some(Touch::Scroll { hit: id.into(), last: point, time, velocity: [0.; 2], scrolling: false });
        }
    }

    /// A native range paints its value directly from the styled attributes.
    /// Keep both session trees current and reuse even a scrolled layout.
    fn repaint_range(&mut self, ed: &Editor, id: &str, center: &rune::Live<[f32; 2]>) -> Option<()> {
        let (doc, styled, _) = self.basis.as_mut()?;
        let (shown_doc, shown_styles, shown_layout) = self.render.as_ref()?;
        if self.canvas_version != ed.version || self.revision != ed.revision()
            || !Arc::ptr_eq(doc, shown_doc) || !Arc::ptr_eq(styled, shown_styles)
        {
            return None;
        }
        let value = self.attrs.get(id)?.get("value")?.as_ref()?;
        let i = *styled.by_id.get(id)?;
        let [_, _, w, h] = shown_layout.boxes[*shown_layout.by_node.get(id)?].rect;
        let (_, _, layout) = self.render.take()?;
        let Node::Element(input) = Arc::make_mut(doc).nodes.get_mut(id)? else { return None };
        input.attributes.insert("value".into(), value.clone());
        Arc::make_mut(&mut Arc::make_mut(styled).nodes[i]).attributes.insert("value".into(), value.clone());
        center.set([sheet_render::form::range_center(&styled.nodes[i], w, h), 0.]);
        self.render = Some((doc.clone(), styled.clone(), layout));
        self.paint_gen = crate::editor::next_frame_gen();
        self.changed.remove(id);
        Some(())
    }

    /// A horizontally scrollable tab strip owns its drag. Fixed tab bars
    /// allow scrubbing even when the press lands on an icon inside a tab.
    fn tab(&self, hit: &str) -> Option<(NodeId, NodeId)> {
        let (doc, styled, layout) = self.render.as_ref()?;
        if !self.can_activate(doc, hit) { return None; }
        let mut tab = None;
        for id in parent_chain(doc, Some(hit), &self.current) {
            let Some(e) = doc.element(&id) else { continue };
            match e.attributes.get("role").map(String::as_str) {
                Some("tab") => tab = Some(id),
                Some("tablist") => {
                    let i = *layout.by_node.get(&id)?;
                    if styled.nodes[layout.boxes[i].styled].style.overflow_x == sheet_css::style::Overflow::Scroll
                        && super::targets::scroll_limit(layout, i)[0] > 0.
                    {
                        return None;
                    }
                    return Some((tab?, id));
                }
                _ => {}
            }
        }
        None
    }

    fn adjust(&mut self, id: &str, kind: Input, mut point: [f32; 2], thumb: &mut Option<Tracking>) -> bool {
        let Some((doc, styled, layout)) = &self.render else { return false };
        let Some(&i) = layout.by_node.get(id) else { return false };
        let b = &layout.boxes[i];
        let node = &styled.nodes[b.styled];
        for parent in parent_chain(doc, Some(id), &self.current).iter().rev() {
            let Some(&index) = layout.by_node.get(parent) else { continue };
            let b = &layout.boxes[index];
            let style = &styled.nodes[b.styled].style;
            if !style.transforms().is_empty() {
                let Some(p) = sheet_render::paint::BoxTransform::new(b.rect, style).unproject(point) else { return false };
                point = p;
            }
        }
        let [x, _, w, h] = b.rect;
        let pos = if node.style.direction == Direction::Rtl { x + w - point[0] } else { point[0] - x };
        let next = if kind == Input::Switch {
            // The track follows physical coordinates even when the value
            // and the endpoints are reversed in a right-to-left screen.
            let height = h.min(w);
            *thumb = Some(Tracking::Switch(((point[0] - x - height * 0.5) / (w - height).max(1.)).clamp(0., 1.)));
            (pos >= w / 2.).then(String::new)
        } else {
            let thumb = sheet_render::form::range_thumb(w, h);
            let f = (pos - thumb * 0.5) / (w - thumb).max(1.);
            Some(value_text(RangeInput::from_attributes(&node.attributes).at(f)))
        };
        let name = attribute(kind);
        if node.attributes.get(name) == next.as_ref() { return false; }
        self.set(id.into(), name, next);
        true
    }

    pub(super) fn range_key(&mut self, id: &str, key: &Key) -> bool {
        let Some((_, styled, _)) = &self.render else { return false };
        let Some(&i) = styled.by_id.get(id) else { return false };
        let node = &styled.nodes[i];
        if Input::of(node.tag().unwrap_or_default(), &node.attributes) != Some(Input::Range) { return false; }
        let range = RangeInput::from_attributes(&node.attributes);
        let step = range.step.unwrap_or((range.max - range.min) / 100.);
        let dx = if node.style.direction == Direction::Rtl { -step } else { step };
        let next = match key {
            Key::Left => range.value - dx,
            Key::Right => range.value + dx,
            Key::Up => range.value + step,
            Key::Down => range.value - step,
            Key::Home => range.min,
            Key::End => range.max,
            _ => return false,
        };
        self.set(id.to_owned(), "value", Some(value_text(range.snap(next))));
        true
    }
}

impl Editor {
    pub(super) fn after_scroll(&mut self, play: &mut Prototype, clock: f64) {
        play.sample(self, clock);
        let actions = play.visible_actions();
        if !actions.is_empty() {
            self.play_actions(play, actions, clock, None);
            play.refresh(self, clock);
        }
    }

    pub(super) fn move_touch(&mut self, point: [f32; 2], drag: &Drag, tx: &mut Tx) -> bool {
        let Some(mut touch) = self.prototype.as_mut().and_then(|play| play.touch.take()) else { return false };
        let Some(mut play) = self.prototype.take() else { return false };
        let now = tx.clock();
        let up = drag.phase == Phase::Up;
        // A vertical swipe starting on a switch still belongs to the list.
        if let Touch::Adjust { id, kind: Input::Switch, dragged: false, .. } = &touch
            && drag.dy.abs() > 6. && drag.dy.abs() > drag.dx.abs()
            && matches!(self.screen_device(&play.current), Some(Device::Phone | Device::Tablet))
        {
            let last = [point[0] - drag.dx / self.zoom, point[1] - drag.dy / self.zoom];
            touch = Touch::Scroll { hit: id.clone(), last, time: now, velocity: [0.; 2], scrolling: false };
        }
        if let Touch::Scroll { hit, scrolling: false, .. } = &touch
            && drag.dx.abs() > 6. && drag.dx.abs() > drag.dy.abs()
            && let Some((_, list)) = play.tab(hit)
        {
            touch = Touch::Tabs { list };
        }
        let consumed = match &mut touch {
            Touch::Tabs { list } => {
                let tab = self.play_hit(&play, point).and_then(|hit| play.tab(&hit))
                    .filter(|(_, group)| group == list).map(|(tab, _)| tab);
                if !up && play.active == tab {
                    tx.live_only();
                } else {
                    self.scrub_tab(&mut play, tab, drag, tx);
                    play.refresh(self, now);
                    self.invalidate_play(&mut play);
                }
                true
            }
            Touch::Adjust { id, kind, before, dragged, thumb } => {
                *dragged |= drag.dx.hypot(drag.dy) > 6.;
                let previous = match thumb { Some(Tracking::Switch(f)) => Some(*f), _ => None };
                if drag.cancelled() {
                    play.set(id.clone(), attribute(*kind), before.take());
                } else if (*kind == Input::Range || *dragged) && play.adjust(id, *kind, point, thumb) {
                    if *kind == Input::Switch { crate::widgets::tick(tx); }
                    if !up {
                        if let Some(Tracking::Range(center)) = thumb && play.repaint_range(self, id, center).is_some() {
                            tx.live_only();
                        } else {
                            play.refresh(self, now);
                            self.invalidate_play(&mut play);
                        }
                    }
                } else if !up && let Some(Tracking::Switch(f)) = thumb && previous != Some(*f) {
                    play.paint_gen = crate::editor::next_frame_gen();
                    self.invalidate_play(&mut play);
                } else if !up {
                    tx.live_only();
                }
                // A tap still runs the control's normal click path on release.
                if up && *dragged { play.active = None; }
                !up
            }
            Touch::Scroll { hit, last, time, velocity, scrolling } => {
                if !drag.cancelled() && (*scrolling || drag.dx.hypot(drag.dy) > 6.) {
                    let delta = [last[0] - point[0], last[1] - point[1]];
                    let result = play.scroll_container(hit, delta);
                    if result.is_some() {
                        if !*scrolling {
                            *scrolling = true;
                            play.active = None;
                            play.hovered = None;
                            play.refresh(self, now);
                        }
                        // Holding still ends a swipe, however fast it was.
                        if now - *time >= 0.09 { *velocity = [0.; 2]; }
                        let dt = (now - *time).clamp(0.008, 0.1) as f32;
                        *velocity = [0, 1].map(|i| (velocity[i] * 0.4 + delta[i] / dt * 0.6).clamp(-3600., 3600.));
                        *last = point;
                        *time = now;
                        if result == Some(true) { self.after_scroll(&mut play, now); }
                        self.invalidate_play(&mut play);
                    }
                    if up && *scrolling && !self.agent_motion.reduced.get()
                        && now - *time < 0.09 && velocity[0].hypot(velocity[1]) > 50.
                    {
                        play.momentum = Some(Momentum { hit: hit.clone(), velocity: *velocity, time: now });
                        tx.wake_after(Duration::ZERO);
                    }
                }
                *scrolling
            }
        };
        if !up { play.touch = Some(touch); }
        self.show_prototype(play);
        consumed
    }

    fn scrub_tab(&mut self, play: &mut Prototype, tab: Option<NodeId>, drag: &Drag, tx: &mut Tx) {
        if drag.phase != Phase::Up {
            if tab.is_some() { crate::widgets::tick(tx); }
            play.active = tab;
            return;
        }
        play.active = None;
        let Some(tab) = tab.filter(|_| !drag.cancelled()) else { return };
        let frame = play.current.clone();
        let focus = play.can_focus(&self.doc, &tab).then(|| tab.clone());
        self.play_focus(play, focus, false, tx);
        if play.current != frame || !play.can_activate(&self.doc, &tab) { return; }
        let mut actions = play.actions(&self.doc, Some(&tab), &Trigger::Release, true);
        let click = play.actions(&self.doc, Some(&tab), &Trigger::Click, true);
        if click.is_empty() { self.activate_control(play, &tab, tx); }
        actions.extend(click);
        self.play_actions(play, actions, tx.clock(), Some(tx));
    }

    pub(super) fn step_momentum(&mut self, play: &mut Prototype, clock: f64, tx: &mut Tx) -> bool {
        let Some(mut glide) = play.momentum.take() else { return false };
        if self.agent_motion.reduced.get() { return false; }
        let dt = (clock - glide.time).clamp(0., 0.08) as f32;
        let decay = (-7.5 * dt).exp();
        let movement = glide.velocity.map(|v| v * (1. - decay) / 7.5);
        if dt > 0. && play.scroll_container(&glide.hit, movement) != Some(true) { return false; }
        glide.velocity = glide.velocity.map(|v| v * decay);
        glide.time = clock;
        if glide.velocity[0].hypot(glide.velocity[1]) > 12. {
            play.momentum = Some(glide);
            tx.wake_after(Duration::ZERO);
        }
        if dt > 0. { self.after_scroll(play, clock); }
        dt > 0.
    }
}

#[cfg(test)]
mod tests {
    use crate::App;
    use rune::{Key, KeyEvent, Runtime};

    fn phone(html: &str) -> (Runtime<App>, String) {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let mut id = String::new();
        app.with_editor(|ed, db| {
            ed.add_preset_frame(db, sheet_model::frames::IPHONE_18_PRO, true);
            let frame = ed.selected.clone().expect("phone");
            assert!(ed.paste_html(db, html));
            id = ed.index.children(&frame)[0].clone();
            ed.select(Some(frame));
        });
        let mut rt = Runtime::new(app, crate::view, (1280., 910.), rune::Env::default());
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.);
        rt.click("canvas/mode/live");
        rt.frame(0.25);
        (rt, id)
    }

    fn pos(rt: &Runtime<App>, id: &str, x: f32, y: f32) -> (f32, f32) {
        let ed = rt.state.editor().expect("editor");
        let [left, top, ..] = ed.displayed_rect(id).expect("control");
        (ed.viewport[0] + ed.pan[0] + (left + x) * ed.zoom, ed.viewport[1] + ed.pan[1] + (top + y) * ed.zoom)
    }

    fn attr(rt: &Runtime<App>, id: &str, name: &str) -> Option<String> {
        let play = rt.state.editor().unwrap().prototype.as_ref().unwrap();
        play.render.as_ref().unwrap().0.element(id).unwrap().attributes.get(name).cloned()
    }

    #[test]
    fn a_glass_tab_bar_previews_the_touch_and_commits_one_tab_on_release() {
        let (mut rt, root) = phone("<div style='position:absolute;top:160px;left:40px;width:300px;height:340px'>
            <div role='tablist' style='display:flex;width:300px;height:60px;-sheet-material:liquid-glass;border-radius:30px'>
              <button role='tab' aria-selected='true' aria-controls='a' style='width:100px'><span>Today</span></button>
              <button role='tab' aria-selected='false' aria-controls='b' style='width:100px'>Week</button>
              <button role='tab' aria-selected='false' aria-disabled='true' style='width:100px'>Month</button>
            </div><div id='a'>Now</div><div id='b' hidden>Later</div></div>");
        let ed = rt.state.editor().unwrap();
        let saved = ed.doc.clone();
        let revision = ed.revision();
        let children = ed.index.children(&root).to_vec();
        let tabs = ed.index.children(&children[0]).to_vec();
        let (x, y) = pos(&rt, &root, 50., 30.);
        let (next, _) = pos(&rt, &root, 150., 30.);
        let (disabled, _) = pos(&rt, &root, 250., 30.);
        for cancel in [true, false] {
            rt.pointer_down(x, y);
            rt.pointer_move(next, y);
            rt.frame(0.03);
            let ed = rt.state.editor().unwrap();
            assert_eq!(ed.prototype.as_ref().unwrap().mobile_press(ed).as_ref(), Some(&tabs[1]));
            assert_eq!(attr(&rt, &tabs[1], "aria-selected").as_deref(), Some("false"));
            if cancel { rt.cancel_pointer(); } else { rt.pointer_up(next, y); }
            rt.frame(0.03);
            assert_eq!(attr(&rt, &tabs[0], "aria-selected").unwrap(), cancel.to_string());
            assert_eq!(attr(&rt, &children[1], "hidden").is_none(), cancel);
            assert_eq!(attr(&rt, &children[2], "hidden").is_some(), cancel);
        }
        rt.pointer_down(next, y);
        rt.pointer_move(disabled, y);
        rt.pointer_up(disabled, y);
        rt.frame(0.03);
        assert_eq!(attr(&rt, &tabs[1], "aria-selected").as_deref(), Some("true"));
        rt.click("canvas/mode/design");
        rt.frame(0.25);
        let ed = rt.state.editor().unwrap();
        assert!(ed.prototype.is_none());
        assert_eq!(ed.revision(), revision);
        assert_eq!(ed.doc, saved);
    }

    #[test]
    fn settings_labels_activate_their_own_switch_and_respect_disabled_inputs() {
        let (mut rt, root) = phone("<div style='position:absolute;top:160px;left:40px;width:300px;height:340px'>
            <label style='display:flex;height:60px'>Rain<input type='checkbox' switch></label>
            <label for='wind' style='display:block;height:60px'>Wind</label><input id='wind' type='checkbox' switch>
            <label style='display:flex;height:60px'>Tide<input type='checkbox' switch disabled></label></div>");
        let ed = rt.state.editor().unwrap();
        let children = ed.index.children(&root).to_vec();
        let input = |i: usize| ed.index.children(&children[i]).last().unwrap().clone();
        let switches = [input(0), children[2].clone(), input(3)];
        for (i, label) in [0, 1, 3].into_iter().enumerate() {
            let (x, y) = pos(&rt, &children[label], 180., 30.);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.016);
            assert_eq!(attr(&rt, &switches[i], "checked").is_some(), i < 2);
        }
    }

    #[test]
    fn range_drag_reuses_layout_unless_css_depends_on_the_value() {
        for dynamic in [false, true] {
            let css = if dynamic { "<style>input[value='100'] {height:60px !important}</style>" } else { "" };
            let (mut rt, id) = phone(&format!("{css}<input type='range' style='position:absolute;top:125px;left:45px;width:240px'>"));
            let (x, y) = pos(&rt, &id, 120., 16.);
            rt.pointer_down(x, y);
            rt.frame(0.016);
            let (start, _) = rt.find("form/thumb").expect("range thumb");
            let before = rt.state.editor().unwrap().prototype.as_ref().unwrap().render.as_ref().unwrap().2.clone();
            rt.pointer_move(x + 170., y);
            rt.frame(0.016);
            let (_, styled, layout) = rt.state.editor().unwrap().prototype.as_ref().unwrap().render.as_ref().unwrap();
            let (end, _) = rt.find("form/thumb").expect("dragged thumb");
            assert!(end > start + 75., "thumb moved from {start} to {end}");
            assert_eq!(std::sync::Arc::ptr_eq(&before, layout), !dynamic);
            assert_eq!(attr(&rt, &id, "value").as_deref(), Some("100"));
            assert_eq!(styled.nodes[styled.by_id[&id]].attributes["value"], "100");
            if dynamic { assert_eq!(layout.boxes[layout.by_node[&id]].rect[3], 60.); }
        }
    }

    #[test]
    fn a_range_tracks_the_pointer_beyond_the_thumb_and_keyboard_ticks_stay_live() {
        let (mut rt, id) = phone("<input type='range' min='10' max='90' step='5' value='20' style='position:absolute;top:125px;left:45px;width:240px'>");
        let saved = rt.state.editor().unwrap().doc.clone();
        let (x, y) = pos(&rt, &id, 120., 16.);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        assert_eq!(attr(&rt, &id, "value").as_deref(), Some("50"));
        rt.pointer_move(x + 240., y + 30.);
        rt.frame(0.016);
        assert_eq!(attr(&rt, &id, "value").as_deref(), Some("90"));
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(attr(&rt, &id, "value").as_deref(), Some("20"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.key(KeyEvent { key: Key::Right, mods: Default::default() });
        rt.frame(0.016);
        assert_eq!(attr(&rt, &id, "value").as_deref(), Some("55"));
        rt.click("canvas/maximize");
        rt.frame(0.38);
        assert_eq!(attr(&rt, &id, "value").as_deref(), Some("55"));
        rt.key(KeyEvent { key: Key::Home, mods: Default::default() });
        rt.frame(0.016);
        assert_eq!(attr(&rt, &id, "value").as_deref(), Some("10"));
        assert_eq!(rt.state.editor().unwrap().doc, saved);
    }

    #[test]
    fn a_switch_tracks_the_pointer_in_rtl_but_a_vertical_drag_scrolls_the_list() {
        use sheet_render::paint::Media;
        let (mut rt, list) = phone("<div style='position:absolute;left:40px;top:120px;width:300px;height:340px;overflow:auto'>
            <input type='checkbox' switch style='position:absolute;top:110px;left:70px;width:80px;height:30px;direction:rtl'>
            <div style='height:1200px'>Settings</div></div>");
        let id = rt.state.editor().unwrap().index.children(&list)[0].clone();
        let (x, y) = pos(&rt, &id, 65., 15.);
        let (middle, _) = pos(&rt, &id, 35., 15.);
        rt.pointer_down(x, y);
        rt.pointer_move(middle, y);
        rt.frame(0.016);
        let Some(super::Tracking::Switch(thumb)) = rt.state.editor().unwrap().tracking(&id) else { panic!("no thumb") };
        assert!((thumb - 0.4).abs() < 0.01);
        assert!(attr(&rt, &id, "checked").is_some());
        rt.cancel_pointer();
        rt.frame(0.016);
        assert!(rt.state.editor().unwrap().tracking(&id).is_none());
        assert!(attr(&rt, &id, "checked").is_none());
        rt.pointer_down(x, y);
        rt.pointer_move(x - 40., y - 70.);
        rt.pointer_up(x - 40., y - 70.);
        rt.frame(0.016);
        let play = rt.state.editor().unwrap().prototype.as_ref().unwrap();
        assert!(play.scroll[&list][1] > 0.);
        assert!(attr(&rt, &id, "checked").is_none());
    }

    #[test]
    fn a_switch_can_be_dragged_or_tapped_and_a_cancel_restores_the_original() {
        let (mut rt, id) = phone("<input type='checkbox' role='switch' style='position:absolute;left:80px;top:180px'>");
        let (x, y) = pos(&rt, &id, 13., 15.);
        let (right, _) = pos(&rt, &id, 38., 15.);
        for cancel in [true, false] {
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_move(right, y);
            rt.frame(0.016);
            assert!(attr(&rt, &id, "checked").is_some());
            if cancel { rt.cancel_pointer(); } else { rt.pointer_up(right, y); }
            rt.frame(0.016);
            assert_eq!(attr(&rt, &id, "checked").is_some(), !cancel);
        }
        rt.pointer_down(right, y);
        rt.pointer_up(right, y);
        rt.frame(0.016);
        assert_eq!(attr(&rt, &id, "checked"), None);
    }

    #[test]
    fn a_swipe_on_a_button_scrolls_its_list_without_a_click_or_canvas_move() {
        let (mut rt, id) = phone("<div style='position:absolute;left:20px;top:120px;width:350px;height:340px;overflow:auto'>
            <button aria-pressed='false' data-state='off' style='width:320px;height:140px'>Toggle</button>
            <div style='height:1200px'>More</div></div>");
        let ed = rt.state.editor().unwrap();
        let button = ed.index.children(&id)[0].clone();
        let camera = ed.editing_camera();
        let (x, y) = pos(&rt, &button, 60., 80.);
        rt.pointer_down(x, y);
        rt.frame(0.02);
        rt.pointer_move(x, y - 70.);
        rt.frame(0.02);
        rt.pointer_up(x, y - 70.);
        rt.frame(0.016);
        let offset = |rt: &Runtime<App>| rt.state.editor().unwrap().prototype.as_ref().unwrap().scroll[&id][1];
        let first = offset(&rt);
        assert!(first >= 70.);
        rt.frame(0.08);
        assert!(offset(&rt) > first);
        assert_eq!(attr(&rt, &button, "aria-pressed").as_deref(), Some("false"));
        assert_eq!(rt.state.editor().unwrap().editing_camera(), camera);
    }
}
