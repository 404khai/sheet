//! Pointer capture inside a mobile frame. Only live state changes, including
//! during a slider drag or a swipe that started on a tappable child.
use std::time::Duration;

use rune::{Drag, Key, Phase, Tx};
use sheet_css::style::Direction;
use sheet_model::{NodeId, controls::{Input, RangeInput}};

use super::{Device, Editor, Prototype, parent_chain};

pub(super) enum Touch {
    Adjust { id: NodeId, kind: Input, before: Option<String>, dragged: bool },
    Scroll { hit: NodeId, last: [f32; 2], time: f64, velocity: [f32; 2], scrolling: bool },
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
    pub(super) fn start_touch(&mut self, ed: &Editor, hit: Option<&str>, point: [f32; 2], time: f64) {
        self.momentum = None;
        self.touch = None;
        let Some(id) = hit else { return };
        let Some((doc, ..)) = &self.render else { return };
        let Some(node) = doc.element(id) else { return };
        if let Some(kind @ (Input::Range | Input::Switch)) = Input::of(&node.tag, &node.attributes) {
            if !self.can_activate(doc, id) { return; }
            let before = node.attributes.get(attribute(kind)).cloned();
            self.touch = Some(Touch::Adjust { id: id.into(), kind, before, dragged: false });
            if kind == Input::Range { self.adjust(id, kind, point); }
        } else if matches!(ed.screen_device(&self.current), Some(Device::Phone | Device::Tablet))
            && !node.attributes.contains_key(sheet_model::three::ATTRIBUTE)
        {
            self.touch = Some(Touch::Scroll { hit: id.into(), last: point, time, velocity: [0.; 2], scrolling: false });
        }
    }

    fn adjust(&mut self, id: &str, kind: Input, mut point: [f32; 2]) -> bool {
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
        let consumed = match &mut touch {
            Touch::Adjust { id, kind, before, dragged } => {
                *dragged |= drag.dx.hypot(drag.dy) > 6.;
                if drag.cancelled() {
                    play.set(id.clone(), attribute(*kind), before.take());
                } else if (*kind == Input::Range || *dragged) && play.adjust(id, *kind, point) {
                    if *kind == Input::Switch { crate::widgets::tick(tx); }
                    if !up || *dragged {
                        play.refresh(self, now);
                        self.invalidate_play(&mut play);
                    }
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
