//! Editor-only feedback, from a tool's first target to the revision it actually wrote.
//! This never alters the document, hit testing, or exported content.
mod badge;
mod paint;
pub(crate) use badge::badges;

use std::cell::Cell;
use std::time::{Duration, Instant};

use rune::{Color, Live, Tx};
use sheet_css::StyledTree;
use sheet_db::Db;
use sheet_model::Document;
use sheet_server::{
    Activity, Presence,
    presence::{Phase, Target},
};

use crate::editor::Editor;

const LIMIT: usize = 4;
const LAND: f32 = 0.92;
const FOCUS: f32 = 0.33;

#[derive(Default)]
pub struct AgentMotion {
    pub reduced: Cell<bool>,
    resume_at: Option<f64>,
    trace: Option<Trace>,
    focus: Option<(Instant, Area)>,
    reveal: Option<Reveal>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Area {
    Layer([f32; 4]),
    Point([f32; 2]),
    Stage,
}

struct Trace {
    call: Option<u64>,
    name: String,
    action: &'static str,
    start: Instant,
    from: [f32; 2],
    start_alpha: f32,
    rects: Vec<Area>,
    phase: Beat,
}

#[derive(Clone, Copy)]
enum Beat {
    Working,
    Inspected(f32),
    Applied,
}

/// Only new subtrees fade in. The alpha is shared with Rune's frame memo and
/// must be restored to 1 even if this animation is interrupted.
struct Reveal {
    started: Instant,
    roots: Vec<String>,
    alpha: Live<f32>,
    previous_stage: Option<Color>,
}

impl Drop for Reveal {
    fn drop(&mut self) {
        self.alpha.set(1.);
    }
}

impl Trace {
    fn age(&self) -> f32 {
        self.start.elapsed().as_secs_f32()
    }

    fn progress(&self) -> f32 {
        let (start, length) = match self.phase {
            Beat::Working => return 0.,
            Beat::Inspected(start) => (start, 0.72),
            Beat::Applied => (0., LAND),
        };
        ((self.age() - start) / length).clamp(0., 1.)
    }

    fn finish(&mut self) {
        if matches!(self.phase, Beat::Working) {
            self.phase = Beat::Inspected(self.age());
        }
    }
}

impl Editor {
    pub fn observe_agents(&mut self, presence: &Presence, now: i64) -> bool {
        let resumed = self.agent_motion.resume_at.take().is_some();
        if !presence.refresh_badges(&self.design.id, now, &mut self.agents)
            && !(resumed && self.agents.iter().any(|a| a.phase == Phase::Running))
        {
            return false;
        }
        if self.prototype.is_some() || self.agent_motion.reduced.get() {
            return true;
        }
        // A new request can replace this one even when it is off-page or fails.
        if let Some(trace) = &mut self.agent_motion.trace
            && !self.agents.iter().any(|a| Some(a.call) == trace.call && a.phase == Phase::Running)
        {
            trace.finish();
        }
        let latest = self
            .agents
            .iter()
            .filter(|a| a.intent.is_some() && a.phase != Phase::Failed)
            .max_by_key(|a| (a.phase == Phase::Running, a.call));
        let Some(a) = latest else { return true };
        if self.agent_motion.active_call(a.call) || (a.phase != Phase::Running && now - a.at_ms > 1200) {
            return true;
        }
        let rects = self.agent_targets(a);
        if rects.is_empty() {
            return true;
        }
        let (from, start_alpha) = self.agent_motion.origin(self, &a.agent.name, rects[0]);
        let phase = if a.phase == Phase::Running { Beat::Working } else { Beat::Inspected(0.) };
        self.agent_motion.trace = Some(Trace {
            call: Some(a.call),
            name: a.agent.name.clone(),
            action: badge::action(a),
            start: Instant::now(),
            from,
            start_alpha,
            rects,
            phase,
        });
        true
    }

    fn agent_targets(&self, a: &Activity) -> Vec<Area> {
        let Some(intent) = &a.intent else { return Vec::new() };
        if intent.draft.as_deref() != self.branch.as_ref().map(|b| b.id.as_str()) {
            return Vec::new();
        }
        let page_scoped = matches!(intent.target, Target::Page | Target::Frame(_)) || a.tool == "getSelection";
        if (page_scoped || intent.page.is_some()) && intent.page != self.page {
            return Vec::new();
        }
        let mut areas = Vec::new();
        match &intent.target {
            Target::Frame(frame) => {
                if let Ok((x, y)) = frame.position(&self.doc, &self.page) {
                    areas.push(Area::Layer([x as f32, y as f32, frame.width as f32, frame.height as f32]));
                }
            }
            Target::Page => areas.push(Area::Stage),
            Target::Layers(ids) => {
                for id in ids {
                    if self.page.as_deref() == Some(id) {
                        areas.push(Area::Stage);
                        break;
                    }
                    if let Some(rect) = self.agent_box(id) {
                        areas.push(Area::Layer(rect));
                    }
                    if areas.len() == LIMIT {
                        break;
                    }
                }
            }
            Target::Canvas => {
                // With no known layer, use the current working area. Do not claim
                // the entire page or pick an unrelated frame.
                let focus = self.selected.as_deref().and_then(|id| self.agent_box(id));
                areas.push(focus.map_or_else(
                    || Area::Point(self.to_page([self.viewport[2] * 0.5, self.viewport[3] * 0.44])),
                    Area::Layer,
                ));
            }
        }
        areas.retain(|a| a.screen(self).is_some());
        areas
    }

    fn agent_box(&self, id: &str) -> Option<[f32; 4]> {
        let mut node = id;
        loop {
            if let Some(rect) = self.displayed_rect(node) {
                return Some(rect);
            }
            node = self.doc.nodes.get(node)?.parent_id()?;
        }
    }

    /// Fast tool calls can begin and finish between display frames. Start the
    /// visual arrival at the first painted frame, never by delaying the write.
    pub fn reload_external(&mut self, db: &Db) -> bool {
        self.show_external(db, |ed| ed.reload(db))
    }

    pub(crate) fn show_external(&mut self, db: &Db, apply: impl FnOnce(&mut Self) -> bool) -> bool {
        if self.agent_motion.resume_at.is_some() {
            return apply(self);
        }
        let before = self.doc.clone();
        let styles = self.styled.clone();
        let previous = self.agent_motion.trace.take();
        if !apply(self) {
            self.agent_motion.trace = previous;
            return false;
        }
        if self.prototype.is_some() || self.agent_motion.reduced.get() {
            return true;
        }
        let name =
            match db.recent_agent_edit(&self.design.id, self.branch.as_ref().map(|b| b.id.as_str()), self.revision()) {
                Ok(Some(name)) => name,
                Ok(None) => return true,
                Err(e) => {
                    eprintln!("Sheet could not identify the author of the latest canvas change ({e}).");
                    return true;
                }
            };
        let (mut rects, roots) = changed_boxes(self, &before, &styles);
        let stage_changed = before.stage_color(&self.page) != self.doc.stage_color(&self.page);
        if stage_changed && rects.is_empty() {
            rects.push(Area::Stage);
        }
        if rects.is_empty() {
            return true;
        }
        self.agent_motion.trace = previous;
        let (from, start_alpha) = self.agent_motion.origin(self, &name, rects[0]);
        let agent = self.agents.iter().find(|a| {
            a.agent.name == name
                && !a.tool.starts_with("get")
                && a.intent
                    .as_ref()
                    .is_some_and(|intent| intent.draft.as_deref() == self.branch.as_ref().map(|b| b.id.as_str()))
        });
        let action =
            if rects[0] == Area::Stage { "Changing background" } else { agent.map_or("Editing", |a| badge::action(a)) };
        let start = Instant::now();
        self.agent_motion.trace = Some(Trace {
            call: agent.map(|a| a.call),
            name,
            action,
            start,
            from,
            start_alpha,
            rects,
            phase: Beat::Applied,
        });
        if stage_changed || !roots.is_empty() {
            self.agent_motion.reveal = Some(Reveal {
                started: start,
                roots,
                alpha: Live::new(0.),
                previous_stage: stage_color(&before, &self.page),
            });
        }
        true
    }

    pub fn stage_fill(&self, fallback: Color) -> Color {
        let color = stage_color(&self.doc, &self.page).unwrap_or(fallback);
        self.agent_motion
            .reveal
            .as_ref()
            .map_or(color, |r| r.previous_stage.unwrap_or(fallback).mix_premul(color, r.alpha.get()))
    }
}

fn stage_color(doc: &Document, page: &Option<String>) -> Option<Color> {
    doc.stage_color(page)
        .and_then(sheet_css::color::parse_color)
        .map(|c| sheet_render::color(c.resolve(sheet_css::Rgba::BLACK)))
}

/// Prefer the outermost changed layer. An imported subtree should arrive as
/// one composition, not a series of overlapping highlights on every glyph.
fn changed_boxes(ed: &Editor, before: &Document, styles: &StyledTree) -> (Vec<Area>, Vec<String>) {
    let mut areas = Vec::new();
    let mut roots = Vec::new();
    let css_changed = before.stylesheets != ed.doc.stylesheets;
    for node in &ed.styled.nodes {
        let Some(id) = node.node_id() else { continue };
        if ed.page.as_deref() == Some(id) {
            continue;
        }
        let old = before.nodes.get(id);
        if old.zip(ed.doc.nodes.get(id)).is_some_and(|(a, b)| std::ptr::eq(a, b) || a == b)
            && !(css_changed && styles.by_id.get(id).is_some_and(|&i| styles.nodes[i].style != node.style))
        {
            continue;
        }
        let Some(rect) = ed.agent_box(id) else { continue };
        let area = Area::Layer(rect);
        if area.screen(ed).is_none() || areas.contains(&area) {
            continue;
        }
        let [x, y, w, h] = rect;
        if areas.iter().any(|a| {
            matches!(*a, Area::Layer([l, t, width, height])
            if l <= x && t <= y && x + w <= l + width && y + h <= t + height)
        }) {
            continue;
        }
        if old.is_none() && ed.displayed_rect(id).is_some() {
            roots.push(id.to_owned());
        }
        areas.push(area);
        if areas.len() == LIMIT {
            break;
        }
    }
    (areas, roots)
}

impl AgentMotion {
    /// Wheel and pinch events leave the edit gesture idle. Clear the overlay once,
    /// then let Rune move the retained canvas without a cursor animation rebuilding it.
    pub fn camera_input(&mut self, tx: &Tx) -> bool {
        self.resume_at = Some(tx.clock() + 0.1);
        let redraw = self.trace.is_some() || self.focus.is_some() || self.reveal.is_some();
        self.clear();
        redraw
    }

    pub fn paused(&self, clock: f64, tx: &mut Tx) -> bool {
        if let Some(due) = self.resume_at && clock < due {
            tx.wake_at(due);
            return true;
        }
        false
    }

    pub fn clear(&mut self) {
        self.trace = None;
        self.reveal = None;
        self.focus = None;
    }

    pub fn focus_layer(&mut self, rect: [f32; 4]) {
        if !self.reduced.get() {
            self.focus = Some((Instant::now(), Area::Layer(rect)));
        }
    }

    pub fn focus_background(&mut self, point: [f32; 2]) {
        if !self.reduced.get() {
            self.focus = Some((Instant::now(), Area::Point(point)));
        }
    }

    pub fn reveal(&self, id: &str) -> Option<&Live<f32>> {
        self.reveal.as_ref().filter(|r| r.roots.iter().any(|root| root == id)).map(|r| &r.alpha)
    }

    fn active_call(&self, call: u64) -> bool {
        self.trace.as_ref().is_some_and(|t| t.call == Some(call))
    }

    fn pulse(&self) -> f32 {
        self.trace.as_ref().map_or(0., |t| t.age() * 6.)
    }

    pub fn step(&mut self, tx: &mut Tx) -> bool {
        if self.trace.is_none() && self.focus.is_none() {
            return false;
        }
        if self.reduced.get() {
            self.clear();
            return true;
        }
        if self.focus.is_some_and(|(at, _)| at.elapsed().as_secs_f32() > FOCUS) {
            self.focus = None;
        }
        if self.trace.as_ref().is_some_and(|t| t.progress() >= 1. || t.age() > 60.) {
            self.trace = None;
            self.reveal = None;
        } else if let Some(reveal) = &self.reveal {
            // A follow-up read can take over the cursor. It must never restart the fade.
            let p = ((reveal.started.elapsed().as_secs_f32() - 0.13) / 0.35).clamp(0., 1.);
            if p >= 1. {
                self.reveal = None;
            } else {
                reveal.alpha.set(p * p * (3. - 2. * p));
            }
        }
        if self.trace.is_some() || self.focus.is_some() {
            tx.wake_after(Duration::from_millis(16));
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use sheet_model::{Operation, Transaction, ops::NodePatch};

    #[test]
    fn wheel_and_pinch_pause_agent_motion_until_the_camera_settles() {
        use sheet_server::{Agent, AgentKind, presence::Intent};
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let design = app.editor().expect("open").design.id.clone();
        let presence = app.presence.clone();
        let agent = Agent { session: "s".into(), kind: AgentKind::Claude, name: "Claude".into() };
        let start = || presence.begin(&design, &agent, "getSelection", &[], Some(Intent {
            draft: None, page: None, target: Target::Canvas,
        }));
        let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.016);
        start();
        rt.update(|app, tx| { crate::poll(app, tx.clock(), tx); });
        rt.frame(0.016);
        let ed = rt.state.editor().expect("open");
        assert!(ed.agent_motion.trace.is_some());
        let (pan, zoom) = (ed.pan, ed.zoom);
        rt.wheel_xy(640., 400., 14., -5.);
        rt.frame(0.06);
        let ed = rt.state.editor().expect("open");
        assert_eq!(ed.pan, [pan[0] + 14., pan[1] - 5.]);
        assert!(ed.agent_motion.trace.is_none());
        let latest = start();
        rt.magnify_event(rune::MagnifyEvent::new(0.1).at(640., 400.).phase(rune::GesturePhase::Began));
        rt.frame(0.06);
        rt.update(|app, tx| {
            crate::poll(app, tx.clock(), tx);
            let ed = app.editor().expect("open");
            assert!(ed.zoom > zoom);
            assert!(ed.agent_motion.trace.is_none(), "the pinch extended the pause");
        });
        rt.frame(0.11);
        rt.update(|app, tx| {
            crate::poll(app, tx.clock(), tx);
            let ed = app.editor().expect("open");
            assert!(ed.agent_motion.active_call(latest), "resume with the current tool");
        });
        rt.wheel_xy(640., 400., -7., 10.);
        rt.frame(0.016); // Dispatch the queued wheel event before advancing past the pause.
        assert!(rt.state.editor().expect("open").agent_motion.trace.is_none());
        rt.frame(0.12);
        rt.update(|app, tx| {
            crate::poll(app, tx.clock(), tx);
            assert!(app.editor().expect("open").agent_motion.active_call(latest), "a long call can span a pan");
        });
    }

    #[test]
    fn the_cursor_precedes_the_write_and_reveals_only_the_new_layer() {
        use sheet_server::{Agent, AgentKind, presence::Intent};
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| ed.add_frame(db, 440., 320., "Window"));
        let presence = app.presence.clone();
        let ed = app.editor().expect("editor");
        let design = ed.design.id.clone();
        let id = ed.selected.clone().expect("frame");
        let revision = ed.revision();
        let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.02);
        let codex = Agent { session: "sheet_test".into(), kind: AgentKind::Codex, name: "Codex".into() };
        let intent = Intent { draft: None, page: None, target: Target::Layers(vec![id.clone()]) };
        let call = presence.begin(&design, &codex, "writeHtml", &[], Some(intent));
        rt.update(|app, tx| {
            let ed = app.editor_mut().expect("editor");
            assert!(ed.observe_agents(&presence, sheet_db::now_ms()));
            assert_eq!(ed.revision(), revision);
            let trace = ed.agent_motion.trace.as_mut().expect("pointer before commit");
            assert!(matches!(trace.phase, Beat::Working));
            trace.start -= Duration::from_millis(420);
            assert!(ed.agent_motion.step(tx));
        });
        rt.frame(0.45);
        assert!(rt.find("agent/cursor").is_some());
        assert!(rt.find("agent/edit/0").is_some());
        assert!(rt.find("presence/sheet_test").is_some());
        rt.update(|app, tx| {
            app.with_editor(|ed, db| {
                let plan = ed
                    .doc
                    .import_html(
                        "<div style='width:260px;height:140px;background:#6246f2'></div>",
                        sheet_model::html::Target::Append { parent: Some(&id) },
                    )
                    .expect("import");
                let child = plan.roots[0].clone();
                db.apply(&design, revision, &Transaction::new("Add", plan.operations), "Codex").expect("write");
                presence.complete(&design, call, true);
                assert!(ed.observe_agents(&presence, sheet_db::now_ms()));
                assert!(ed.reload_external(db));
                assert!(ed.agent_motion.reveal(&id).is_none());
                let alpha = ed.agent_motion.reveal(&child).expect("child fades in").clone();
                assert!(alpha.get() < 0.1);
                let trace = ed.agent_motion.trace.as_mut().expect("arrival");
                assert!(trace.start_alpha > 0.9, "the pointer stays visible across commit");
                trace.start -= Duration::from_millis(245);
                ed.agent_motion.reveal.as_mut().expect("arrival").started -= Duration::from_millis(245);
                ed.agent_motion.step(tx);
                assert!(alpha.get() > 0.1 && alpha.get() < 1.);
                let progress = alpha.get();
                let read = Intent { draft: None, page: None, target: Target::Layers(vec![child]) };
                presence.begin(&design, &codex, "getComputedStyles", &[], Some(read));
                assert!(ed.observe_agents(&presence, sheet_db::now_ms()));
                ed.agent_motion.step(tx);
                assert!(alpha.get() >= progress, "a following inspection cannot rewind an edit");
                let elsewhere = Intent { draft: None, page: Some("another".into()), target: Target::Page };
                presence.begin(&design, &codex, "applyWebTransaction", &[], Some(elsewhere));
                assert!(ed.observe_agents(&presence, sheet_db::now_ms()));
                assert!(matches!(ed.agent_motion.trace.as_ref().expect("last trace").phase, Beat::Inspected(_)));
                presence.finish(&design, &codex.session);
                ed.observe_agents(&presence, sheet_db::now_ms());
                ed.agent_motion.clear();
                assert_eq!(alpha.get(), 1., "interruptions restore memoized layers");
                let stage = Transaction::new(
                    "Page color",
                    vec![Operation::PageSetStage { page_id: None, color: Some("#c2faff".into()) }],
                );
                db.apply(&design, ed.revision(), &stage, "Codex").expect("stage change");
                assert!(ed.reload_external(db));
                assert_eq!(ed.agent_motion.trace.as_ref().expect("page feedback").rects, vec![Area::Stage]);
                assert_eq!(ed.stage_fill(Color::BLACK), Color::BLACK);
                ed.agent_motion.clear();
                assert_ne!(ed.stage_fill(Color::BLACK), Color::BLACK);
                ed.select(None);
                ed.select(Some(id.clone()));
                assert!(matches!(ed.agent_motion.focus, Some((_, Area::Layer(_)))));
                assert!(ed.agent_motion.trace.is_none(), "a local selection has no agent pointer");
            })
        });
    }

    #[test]
    fn only_fresh_agent_edits_on_the_visible_target_get_a_trace() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| ed.add_rect(db, [20., 30., 100., 80.]));
        let mut rt = rune::Runtime::new(app, crate::view, (1200., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.016);
        assert!(rt.find("components/divider").is_some());
        rt.update(|app, tx| {
            app.with_editor(|ed, db| {
                ed.set_camera([40., 40.], 1.);
                let id = ed.selected.clone().expect("rectangle");
                let change = |color: &str| {
                    Transaction::new(
                        "Recolor",
                        vec![Operation::NodePatch {
                            id: id.clone(),
                            patch: NodePatch::Element {
                                tag: None,
                                attributes: Default::default(),
                                styles: [("background".into(), Some(color.into()))].into(),
                            },
                        }],
                    )
                };
                let design = ed.design.id.clone();
                assert!(ed.viewport[2] > 0. && ed.viewport[3] > 0., "{:?}", ed.viewport);
                assert!(!ed.agent_motion.reduced.get(), "motion enabled");
                let before = ed.doc.clone();
                db.apply(&design, ed.revision(), &change("#abd"), "Codex").expect("agent change");
                assert!(ed.reload_external(db));
                assert_eq!(
                    db.recent_agent_edit(&design, None, ed.revision()).expect("author").as_deref(),
                    Some("Codex")
                );
                assert_ne!(before.nodes.get(&id), ed.doc.nodes.get(&id));
                assert!(ed.displayed_rect(&id).is_some());
                let trace = ed.agent_motion.trace.as_mut().expect("visible agent edit");
                assert_eq!(trace.rects.len(), 1);
                trace.start -= Duration::from_secs(1);
                assert!(ed.agent_motion.step(tx));
                assert!(!ed.agent_motion.step(tx));
                db.apply(&design, ed.revision(), &change("#bcd"), "editor").expect("person");
                assert!(ed.reload_external(db));
                assert!(ed.agent_motion.trace.is_none());
                let draft = db.create_draft(&design, "Proposal").expect("branch");
                ed.switch_branch(db, Some(&draft.id));
                db.apply_draft_tx_as(&design, &draft.id, ed.revision(), &change("#bce"), "Codex").expect("draft");
                assert!(ed.reload_external(db));
                assert!(ed.agent_motion.trace.is_some());
                ed.agent_motion.reduced.set(true);
                ed.agent_motion.step(tx);
                db.apply_draft_tx_as(&design, &draft.id, ed.revision(), &change("#bcf"), "Codex").expect("draft");
                assert!(ed.reload_external(db));
                assert!(ed.agent_motion.trace.is_none());
            })
        });
    }
}
