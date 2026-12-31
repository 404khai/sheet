//! Editor-only feedback, from a tool's first target to the revision it actually wrote.
//! This never alters the document, hit testing, or exported content.
mod badge;
pub(crate) mod dither;
mod follow;
mod paint;
mod reveal;
use reveal::Reveal;
pub(crate) use badge::{badges, width as badges_width};

use std::cell::Cell;
use std::time::Duration;
use rune::time::Instant;

use rune::{Color, Live, Tx};
use sheet_css::StyledTree;
use sheet_db::Db;
use sheet_model::{Document, PageId};
use sheet_server::{
    Activity, Agent, AgentKind, Presence,
    presence::{Intent, Phase, Target},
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
    follow: follow::Follow,
    glide: Option<follow::Glide>,
    insert: Option<follow::InsertReveal>,
    /// The last target the camera went to, so each target is visited once.
    followed: Option<(Option<u64>, Area)>,
    /// One session drives the cursor, follow control and camera together.
    leader: Option<Agent>,
    observed: Option<(u64, Phase)>,
    /// A write can outlive its badge (final previews, stdio and follow-up reads).
    recent: Vec<RecentEdit>,
    /// Last unseen agent revision and when the background tab noticed it.
    parked_edit: Option<(i64, i64)>,
    /// When following last brought you to another page; it fades in from here.
    arrived: Option<Instant>,
    scroll_to_page: bool,
}

struct RecentEdit {
    agent: Agent,
    call: Option<u64>,
    at_ms: i64,
    page: Option<PageId>,
    layer: Option<String>,
}

fn writes(a: &Activity) -> bool {
    !a.tool.starts_with("get") && (a.intent.is_some() || a.tool == "createPage")
}

/// How long a page reached by following takes to fade in.
const ARRIVE: f32 = 0.32;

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
    /// A write the camera flies to while following.
    follows: bool,
}

#[derive(Clone, Copy)]
enum Beat {
    Working,
    Inspected(f32),
    Applied,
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

impl AgentMotion {
    pub(crate) fn note_tab_revision(&mut self, db: &Db, design: &sheet_db::DesignSummary, revision: i64, now: i64) -> Result<(), sheet_db::DbError> {
        if revision > design.revision
            && self.parked_edit.is_none_or(|(seen, _)| seen != revision)
            && db.recent_agent_edit(&design.id, revision)?.is_some()
        {
            self.parked_edit = Some((revision, now));
        }
        Ok(())
    }

    pub(crate) fn tab_active(&self, revision: i64, now: i64) -> bool {
        self.parked_edit.is_some_and(|(rev, at)| rev > revision && now - at < dither::LINGER_MS)
            || self.recent.iter().any(|edit| now - edit.at_ms < dither::LINGER_MS)
    }
}

impl Editor {
    /// Parked tabs only need the revision and author, never a layout or a copy
    /// of the document. Standalone MCP processes do not share live presence.
    pub fn refresh_tab_activity(&mut self, db: &Db, now: i64) -> Result<(), sheet_db::DbError> {
        if let Some(rev) = db.revision(&self.design.id)? {
            self.agent_motion.note_tab_revision(db, &self.design, rev, now)?;
        }
        Ok(())
    }

    pub fn recent_tab_activity(&self, now: i64) -> bool {
        self.agent_motion.tab_active(self.revision(), now)
    }

    pub fn observe_agents(&mut self, presence: &Presence, now: i64) -> bool {
        let resumed = self.agent_motion.resume_at.take().is_some();
        let refreshed = presence.refresh_badges(&self.design.id, now, &mut self.agents);
        let motion = &mut self.agent_motion;
        let count = motion.recent.len();
        // Keep the last written layer between calls, even after the dither stops.
        // A disconnected session yields immediately to any remaining writer.
        motion.recent.retain(|edit| {
            let connected = self.agents.iter().any(|a| a.agent == edit.agent);
            connected || (now - edit.at_ms < dither::LINGER_MS
                && (edit.agent.session.is_empty() || self.agents.is_empty()))
        });
        let expired = motion.recent.len() != count;
        if !refreshed && !resumed && !expired {
            return false;
        }
        // The server keeps sessions in arrival order, even when a newer call
        // replaces a badge. Never let a different writer steal an active follow.
        let changed = !self.participants().any(|agent| Some(agent) == self.agent_motion.leader.as_ref());
        if changed {
            let first = self.participants().next().cloned();
            self.agent_motion.choose(first);
        }
        if !self.agent_motion.present() {
            self.agent_motion.follow = follow::Follow::On;
        }
        let latest = self.agents.iter().find(|a| Some(&a.agent) == self.agent_motion.leader.as_ref()).cloned();
        let observed = latest.as_ref().map(|a| (a.call, a.phase));
        if self.agent_motion.observed == observed && !resumed {
            return refreshed || expired || changed;
        }
        self.agent_motion.observed = observed;
        if self.prototype.is_some() {
            return true;
        }
        // A new request can replace this one even when it is off-page or fails.
        if let Some(trace) = &mut self.agent_motion.trace
            && !self.agents.iter().any(|a| Some(a.call) == trace.call && a.phase == Phase::Running)
        {
            trace.finish();
        }
        let Some(a) = latest.filter(|a| dither::working(a, now)) else { return true };
        let a = a.as_ref();
        if self.agent_motion.active_call(a.call) || a.intent.is_none() {
            return true;
        }
        self.trace_activity(a);
        true
    }

    fn trace_activity(&mut self, a: &Activity) {
        // Reads hop between layers quickly; only a write moves your camera.
        let follows = writes(a) && a.intent.as_ref().is_some_and(|i| !matches!(i.target, Target::Canvas));
        // Tool calls often finish before the editor sees them: a recent
        // completed write still says where the agent is.
        if writes(a) {
            self.follow_to_page(a);
        }
        let rects = self.agent_targets(a);
        if rects.is_empty() {
            return;
        }
        if self.agent_motion.reduced.get() {
            if follows && let Area::Layer(rect) = rects[0] {
                self.glide_to(rect);
            }
            return;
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
            follows,
        });
    }

    fn agent_targets(&self, a: &Activity) -> Vec<Area> {
        let Some(intent) = &a.intent else { return Vec::new() };
        let page_scoped = matches!(intent.target, Target::Page | Target::Frame(_)) || a.tool == "getSelection";
        if (page_scoped || intent.page.is_some()) && intent.page != self.page {
            return Vec::new();
        }
        let mut areas = Vec::new();
        match &intent.target {
            Target::Frame(frame) => {
                if let Ok((x, y)) = frame.position(&self.doc, &self.page, &self.styled, &self.layout) {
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
        // While following, an off-screen target is where the camera goes next.
        let following = self.agent_motion.following();
        areas.retain(|a| following && matches!(a, Area::Layer(_)) || a.screen(self).is_some());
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

    /// The top-level frame on this page that holds `id`.
    pub(crate) fn top_level(&self, id: &str) -> Option<String> {
        let mut node = id;
        loop {
            let parent = self.doc.nodes.get(node)?.parent_id();
            if parent == self.page.as_deref() {
                return Some(node.to_owned());
            }
            node = parent?;
        }
    }

    fn connected_here(&self) -> impl Iterator<Item = &Activity> {
        self.agents.iter().map(|a| a.as_ref())
    }

    fn working_here(&self, now: i64) -> impl Iterator<Item = &Activity> {
        self.connected_here().filter(move |a| dither::working(a, now))
    }

    /// Follow sessions, not individual calls. A final preview can also retire
    /// a session between frames, leaving just its freshly saved location.
    fn participants(&self) -> impl Iterator<Item = &Agent> {
        let live = self.connected_here().map(|a| &a.agent);
        let finished = self.agent_motion.recent.iter()
            .filter(|edit| !self.agents.iter().any(|a| a.agent.name == edit.agent.name))
            .map(|edit| &edit.agent);
        live.chain(finished)
    }

    fn working_edits(&self, now: i64) -> impl Iterator<Item = &RecentEdit> {
        self.agent_motion.recent.iter().filter(move |edit| {
            now - edit.at_ms < dither::LINGER_MS && !self.agents.iter().any(|a| {
                a.agent.name == edit.agent.name && writes(a) && edit.call != Some(a.call)
            })
        })
    }

    /// The top-level frames an agent is working in on this page.
    pub fn agent_frames(&self, now: i64) -> Vec<String> {
        let mut frames: Vec<String> = Vec::new();
        for a in self.working_here(now) {
            let layers = match a.intent.as_ref().map(|i| &i.target) {
                Some(Target::Layers(ids)) => ids.as_slice(),
                _ => &[],
            };
            // A new frame is known only by where it goes until the write names it.
            if let Some(frame) = self.placed_frame(a) && !frames.contains(&frame) {
                frames.push(frame);
            }
            for id in layers.iter().chain(&a.node_ids) {
                if let Some(frame) = self.top_level(id)
                    && !frames.contains(&frame)
                {
                    frames.push(frame);
                }
            }
        }
        for edit in self.working_edits(now) {
            if let Some(frame) = edit.layer.as_deref().and_then(|id| self.top_level(id))
                && !frames.contains(&frame)
            {
                frames.push(frame);
            }
        }
        frames
    }

    /// The frame standing where a `createFrame` call said it would put one.
    fn placed_frame(&self, a: &Activity) -> Option<String> {
        let Intent { page, target: Target::Frame(frame) } = a.intent.as_ref()? else { return None };
        if page != &self.page { return None; }
        // Without a position the call takes the next free space, which is empty by definition.
        let (left, top) = (frame.left? as f32, frame.top? as f32);
        let wanted = [left, top, frame.width as f32, frame.height as f32];
        self.page_frames()
            .filter(|id| self.displayed_rect(id).is_some_and(|rect| rect.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1.)))
            .last().map(str::to_owned)
    }

    pub fn working_pages(&self, now: i64) -> impl Iterator<Item = PageId> {
        self.working_here(now).filter_map(|a| self.agent_page(a))
            .chain(self.working_edits(now).filter_map(|edit| edit.page.clone()))
    }

    pub fn agent_on_page(&self, page: &PageId, now: i64) -> bool {
        self.working_pages(now).any(|p| &p == page)
    }

    /// The page `a` is working on, when it can be told.
    fn agent_page(&self, a: &Activity) -> Option<Option<String>> {
        match a.intent.as_ref() {
            Some(intent) if intent.page.is_some() || matches!(intent.target, Target::Page | Target::Frame(_)) => {
                Some(intent.page.clone())
            }
            // A layer's page is wherever the layer lives.
            Some(Intent { target: Target::Layers(ids), .. }) => ids.iter().chain(&a.node_ids).find_map(|id| self.page_of(id)),
            // Appending at the document root explicitly targets the implicit first page.
            Some(Intent { target: Target::Canvas, .. }) if matches!(a.tool.as_str(), "writeHtml" | "insertShader" | "insertSvg" | "insertIcon") => Some(None),
            _ => a.node_ids.iter().find_map(|id| self.page_of(id)),
        }
    }

    /// While following, go to the page an agent starts writing on. The new
    /// page fades in under its saved camera, then the camera flies to the target.
    fn follow_to_page(&mut self, a: &Activity) {
        if let Some(page) = self.agent_page(a) {
            self.go_to_agent_page(page);
        }
    }

    fn can_follow(&self) -> bool {
        self.agent_motion.following() && self.prototype.is_none() && self.gesture.is_idle()
            && self.canvas_text.is_none() && self.page_edit.is_none()
    }

    fn go_to_agent_page(&mut self, page: Option<String>) -> bool {
        if page == self.page || !self.can_follow() || page.as_deref().is_some_and(|id| !self.doc.is_page_node(id)) {
            return false;
        }
        self.set_page(page);
        if !self.fitted {
            self.fit_or_restore();
        }
        self.agent_motion.arrived = (!self.agent_motion.reduced.get()).then(Instant::now);
        self.agent_motion.scroll_to_page = self.pages_expanded;
        true
    }

    /// The page holding layer `id`, or `None` for a layer not in the document.
    fn page_of(&self, id: &str) -> Option<Option<String>> {
        self.doc.nodes.contains_key(id).then(|| sheet_render::page_of(&self.doc, id))
    }

    /// A later read can replace the request before the editor sees the write.
    /// Prefer the new subtree, even when a tool reports one of its descendants.
    fn edit_location(
        &self, before: &Document, edit: &sheet_db::AgentEdit, activity: Option<&Activity>, batched: bool,
    ) -> (Option<PageId>, Option<String>) {
        let changed = |id: &str| self.doc.nodes.get(id).is_some_and(|node| {
            before.nodes.get(id).is_none_or(|old| !std::ptr::eq(old, node) && old != node)
        });
        let mut layer = edit.layer.as_deref().filter(|id| self.doc.nodes.contains_key(*id))
            .or_else(|| activity?.node_ids.iter().find(|id| changed(id)).map(String::as_str));
        // A document-wide diff cannot attribute changes to individual writers.
        if layer.is_none() && !batched && !before.nodes.shares_storage(&self.doc.nodes) {
            layer = self.doc.nodes.keys().find(|id| !before.nodes.contains_key(id))
                .or_else(|| self.doc.nodes.keys().find(|id| changed(id))).map(String::as_str);
        }
        while let Some(id) = layer
            && !before.nodes.contains_key(id)
            && let Some(parent) = self.doc.nodes.get(id).and_then(|n| n.parent_id())
            && !before.nodes.contains_key(parent) && !self.doc.is_page_node(parent)
        {
            layer = Some(parent);
        }
        let page = layer.and_then(|id| self.page_of(id))
            .or_else(|| activity.and_then(|a| self.agent_page(a)))
            .or_else(|| self.doc.pages().into_iter().map(|p| p.id).find(|p| before.stage_color(p) != self.doc.stage_color(p)));
        (page, layer.map(str::to_owned))
    }

    fn remember_edit(&mut self, before: &Document, edit: sheet_db::AgentEdit, batched: bool) {
        let live = self.connected_here().find(|a| a.agent.name == edit.author);
        let activity = live.filter(|a| writes(a));
        let (page, layer) = self.edit_location(before, &edit, activity, batched);
        let writer = live.map(|a| &a.agent)
            .or_else(|| self.agent_motion.leader.as_ref().filter(|a| a.name == edit.author))
            .cloned().unwrap_or_else(|| Agent {
                chat: None, kind: AgentKind::from_client(&edit.author), name: edit.author, session: String::new(),
            });
        let recent = RecentEdit { agent: writer, call: activity.map(|a| a.call), at_ms: edit.at_ms, page, layer };
        let motion = &mut self.agent_motion;
        if motion.leader.is_none() {
            motion.choose(Some(recent.agent.clone()));
        }
        if let Some(last) = motion.recent.iter_mut().find(|last| last.agent.name == recent.agent.name) {
            *last = recent;
        } else {
            motion.recent.push(recent);
        }
    }

    /// Fast tool calls can begin and finish between display frames. Start the
    /// visual arrival at the first painted frame, never by delaying the write.
    pub fn reload_external(&mut self, db: &Db) -> bool {
        self.show_external(db, |ed| ed.reload(db))
    }

    pub(crate) fn show_external(&mut self, db: &Db, apply: impl FnOnce(&mut Self) -> bool) -> bool {
        let before = self.doc.clone();
        let styles = self.styled.clone();
        let previous = self.agent_motion.trace.take();
        let pending = self.agent_motion.reveal.take();
        let arrived = self.agent_motion.arrived;
        let revision = self.revision();
        if !apply(self) {
            self.agent_motion.trace = previous;
            self.agent_motion.reveal = pending;
            return false;
        }
        self.agent_motion.arrived = arrived;
        if self.prototype.is_some() || self.revision() == revision {
            return true;
        }
        let edits = match db.recent_agent_edits(&self.design.id, revision, self.revision()) {
            Ok(edits) if edits.is_empty() => return true,
            Ok(edits) => edits,
            Err(e) => {
                eprintln!("Sheet could not identify the authors of recent canvas changes ({e}).");
                return true;
            }
        };
        let batched = self.revision() > revision + 1;
        let mut followed = false;
        for edit in edits {
            followed |= self.agent_motion.leader.as_ref().is_none_or(|leader| leader.name == edit.author);
            self.remember_edit(&before, edit, batched);
        }
        if self.agent_motion.resume_at.is_some() {
            return true;
        }
        if !followed {
            // An unrelated save must not interrupt the selected agent's flight.
            self.agent_motion.trace = previous;
            self.agent_motion.reveal = pending.filter(|r| r.still_fits(self));
            if !self.agent_motion.reduced.get() && self.agent_motion.reveal.is_none() {
                let (_, roots) = changed_boxes(self, &before, &styles);
                if !roots.is_empty() {
                    self.agent_motion.reveal = Some(Reveal::new(self, &roots, Instant::now(), stage_color(&before, &self.page)));
                }
            }
            return true;
        }
        let Some(edit) = self.agent_motion.recent.iter().find(|e| Some(&e.agent) == self.agent_motion.leader.as_ref()) else {
            return true;
        };
        let name = edit.agent.name.clone();
        let call = edit.call;
        let page = edit.page.clone();
        let layer = edit.layer.clone();
        // Layout on the destination page before deriving the reveal. A new page
        // and its first frame can arrive together in the same database read.
        let switched = page.is_some_and(|page| self.go_to_agent_page(page));
        let (mut rects, roots) = changed_boxes(self, &before, &styles);
        if batched && let Some(id) = layer.as_deref().filter(|id| !self.doc.is_page_node(id))
            && let Some(rect) = self.agent_box(id)
        {
            let target = Area::Layer(rect);
            rects.retain(|area| *area != target);
            rects.insert(0, target);
            rects.truncate(LIMIT);
        } else if let Some(root) = roots.first()
            && let Some(edit) = self.agent_motion.recent.iter_mut().find(|edit| edit.agent.name == name)
        {
            edit.layer = Some(root.clone());
        }
        let stage_changed = before.stage_color(&self.page) != self.doc.stage_color(&self.page);
        if stage_changed && rects.is_empty() {
            rects.push(Area::Stage);
        }
        if rects.is_empty() {
            return true;
        }
        if self.agent_motion.reduced.get() {
            if let Area::Layer(rect) = rects[0] {
                self.glide_to(rect);
            }
            return true;
        }
        if !switched {
            self.agent_motion.trace = previous;
        }
        let (from, start_alpha) = self.agent_motion.origin(self, &name, rects[0]);
        let agent = self.agents.iter().find(|a| Some(a.call) == call).map(|a| a.as_ref());
        let action =
            if rects[0] == Area::Stage { "Changing background" } else { agent.map_or("Editing", |a| badge::action(a)) };
        let start = Instant::now();
        self.agent_motion.trace = Some(Trace {
            call,
            name,
            action,
            start,
            from,
            start_alpha,
            rects,
            phase: Beat::Applied,
            follows: true,
        });
        if stage_changed || !roots.is_empty() {
            self.agent_motion.reveal = Some(Reveal::new(self, &roots, start, stage_color(&before, &self.page)));
        }
        true
    }

    pub fn stage_fill(&self, fallback: Color) -> Color {
        let color = self.stage_rgba().map(sheet_render::color).unwrap_or(fallback);
        self.agent_motion
            .reveal
            .as_ref()
            .map_or(color, |r| r.previous_stage.unwrap_or(fallback).mix_premul(color, r.stage_alpha))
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
        // A stylesheet can restyle the parent in the very transaction that
        // inserts its children. Find new roots by ancestry, not box overlap.
        if old.is_none() && let Some(element) = ed.doc.element(id)
            && element.parent_id.as_deref().is_none_or(|p| before.nodes.contains_key(p) || ed.page.as_deref() == Some(p))
            && let Some(rect) = ed.displayed_rect(id)
            && (ed.agent_motion.following() || Area::Layer(rect).screen(ed).is_some())
        {
            roots.push(id.to_owned());
            if roots.len() == LIMIT { break; }
        }
        if areas.len() == LIMIT || !roots.is_empty() { continue; }
        if old.zip(ed.doc.nodes.get(id)).is_some_and(|(a, b)| std::ptr::eq(a, b) || a == b)
            && !(css_changed && styles.by_id.get(id).is_some_and(|&i| styles.nodes[i].style != node.style))
        {
            continue;
        }
        let Some(rect) = ed.agent_box(id) else { continue };
        let area = Area::Layer(rect);
        if (area.screen(ed).is_none() && !ed.agent_motion.following()) || areas.contains(&area) {
            continue;
        }
        let [x, y, w, h] = rect;
        if areas.iter().any(|a| {
            matches!(*a, Area::Layer([l, t, width, height])
            if l <= x && t <= y && x + w <= l + width && y + h <= t + height)
        }) {
            continue;
        }
        areas.push(area);
    }
    if !roots.is_empty() {
        areas = roots.iter().filter_map(|id| ed.displayed_rect(id).map(Area::Layer)).collect();
    }
    (areas, roots)
}

impl AgentMotion {
    pub(crate) fn moving_camera(&self) -> bool {
        self.insert.is_some() || self.glide.is_some()
    }

    /// Wheel and pinch events leave the edit gesture idle. Clear the overlay once,
    /// then let Rune move the retained canvas without a cursor animation rebuilding it.
    pub fn camera_input(&mut self, tx: &Tx) -> bool {
        self.resume_at = Some(tx.clock() + 0.1);
        let redraw = self.trace.is_some() || self.focus.is_some() || self.reveal.is_some() || self.arrived.is_some();
        // Your camera wins: stop following until you ask again.
        let pill = self.present() && self.follow == follow::Follow::On;
        self.pause_follow();
        self.clear();
        redraw || pill
    }

    pub fn paused(&self, clock: f64, tx: &mut Tx) -> bool {
        if let Some(due) = self.resume_at && clock < due {
            tx.wake_at(due);
            return true;
        }
        false
    }

    pub fn clear(&mut self) {
        self.cancel_insert();
        self.trace = None;
        self.reveal = None;
        self.focus = None;
        self.arrived = None;
    }

    pub(crate) fn cancel_insert(&mut self) {
        self.insert = None;
    }

    /// An agent is at work in this design.
    pub fn present(&self) -> bool {
        self.leader.is_some()
    }

    fn choose(&mut self, agent: Option<Agent>) {
        self.leader = agent;
        self.observed = None;
        self.land();
        if let Some(trace) = &mut self.trace {
            trace.finish();
            trace.follows = false;
        }
    }

    /// Ends a camera flight where it is, for a page change.
    pub fn land(&mut self) {
        self.glide = None;
        self.followed = None;
        self.scroll_to_page = false;
    }

    pub fn focus_layer(&mut self, rect: [f32; 4]) {
        if !self.reduced.get() {
            self.focus = Some((Instant::now(), Area::Layer(rect)));
        }
    }

    pub fn has_reveal(&self) -> bool {
        self.reveal.is_some()
    }

    pub fn reveal(&self, id: &str) -> Option<&Live<f32>> {
        self.reveal.as_ref()?.alpha(id)
    }

    pub fn revealing_frame(&self, id: &str) -> bool {
        self.reveal.as_ref().is_some_and(|r| r.frames.iter().any(|frame| frame == id))
    }

    fn active_call(&self, call: u64) -> bool {
        self.trace.as_ref().is_some_and(|t| t.call == Some(call))
    }

    pub fn step(&mut self, tx: &mut Tx) -> bool {
        let arriving = self.arrived.is_some();
        if self.arrived.is_some_and(|at| at.elapsed().as_secs_f32() > ARRIVE) {
            self.arrived = None;
        }
        if self.trace.is_none() && self.focus.is_none() && self.reveal.is_none() && self.arrived.is_none() {
            return arriving;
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
        }
        // Inspections can replace the cursor while the new layers are still arriving.
        if self.reveal.as_mut().is_some_and(Reveal::step) {
            self.reveal = None;
        }
        if self.trace.is_some() || self.focus.is_some() || self.reveal.is_some() || self.arrived.is_some() {
            tx.wake_after(Duration::ZERO);
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use sheet_model::{Operation, Transaction, ops::NodePatch};

    #[test]
    fn two_writes_between_frames_keep_both_locations_and_follow_the_first() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_page(db);
            let other = ed.page.clone();
            ed.viewport = [0., 0., 1120., 740.];
            let insert = |parent| ed.doc.import_html(
                "<nav style='width:600px;height:70px'><button>Open</button></nav>",
                sheet_model::html::Target::Append { parent },
            ).expect("navbar");
            let first = insert(None);
            let second = insert(other.as_deref());
            let revision = ed.revision();
            db.apply(&ed.design.id, revision, &Transaction::new("First", first.operations), "Codex").expect("first");
            db.apply(&ed.design.id, revision + 1, &Transaction::new("Second", second.operations), "Claude").expect("second");
            assert!(ed.reload_external(db));
            assert_eq!(ed.page, None);
            assert!(ed.agent_motion.reveal(&first.roots[0]).is_some());
            let agents: Vec<_> = ed.participants().cloned().collect();
            assert_eq!(agents.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Codex", "Claude"]);
            assert!(ed.agent_on_page(&other, sheet_db::now_ms()));
            ed.agent_motion.reduced.set(true);
            ed.toggle_follow(&agents[1]);
            assert_eq!(ed.page, other);
            assert!(ed.agent_motion.glide.is_none() && ed.agent_motion.arrived.is_none());
            ed.toggle_follow(&agents[0]);
            assert_eq!(ed.page, None);
            ed.observe_agents(&Presence::default(), sheet_db::now_ms() + dither::LINGER_MS);
            assert!(!ed.agent_motion.present());
        });
    }

    #[test]
    fn one_writer_owns_the_camera_until_it_leaves() {
        use sheet_server::{Agent, AgentKind};
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| ed.add_page(db));
        let presence = app.presence.clone();
        let ed = app.editor_mut().expect("editor");
        let design = ed.design.id.clone();
        let second = ed.page.clone();
        let first = Agent { chat: None, session: "a".into(), kind: AgentKind::Codex, name: "Codex".into() };
        let other = Agent { chat: None, session: "b".into(), kind: AgentKind::Codex, name: "Codex 2".into() };
        let write = |agent, page| presence.begin(&design, agent, "writeHtml", &[], Some(Intent {
            page, target: Target::Canvas,
        }));
        let call = write(&first, second.clone());
        ed.observe_agents(&presence, sheet_db::now_ms());
        presence.complete(&design, call, true);
        write(&other, None);
        let between_calls = sheet_db::now_ms() + dither::LINGER_MS + 1;
        ed.observe_agents(&presence, between_calls);
        assert!(!ed.agent_on_page(&second, between_calls), "completed work stops dithering");
        assert_eq!(ed.agent_motion.leader.as_ref(), Some(&first), "a gap between calls keeps the same session");
        assert_eq!(ed.page, second, "the second session cannot steal the camera");
        presence.finish(&design, &first.session);
        ed.observe_agents(&presence, sheet_db::now_ms());
        assert_eq!(ed.page, None, "a top-level write without a page id belongs on Page 1");
    }

    #[test]
    fn the_first_session_is_followed_and_each_icon_can_switch_or_pause() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| ed.add_page(db));
        let ed = app.editor().expect("editor");
        let design = ed.design.id.clone();
        let page = ed.page.clone();
        let presence = app.presence.clone();
        let first = Agent { chat: None, session: "first".into(), kind: AgentKind::Codex, name: "Codex".into() };
        let second = Agent { chat: None, session: "second".into(), kind: AgentKind::Codex, name: "Codex 2".into() };
        let write = |agent, page| presence.begin(&design, agent, "writeHtml", &[], Some(Intent {
            page, target: Target::Canvas,
        }));
        let mut rt = rune::Runtime::new(app, crate::view, (1200., 800.), rune::Env::default());
        rt.poll = Some(crate::poll);
        rt.frame(0.);
        write(&first, None);
        write(&second, page.clone());
        rt.frame(0.016);
        rt.frame(0.25);
        let current = |rt: &rune::Runtime<crate::App>| {
            let ed = rt.state.editor().expect("editor");
            (ed.agent_motion.leader.clone(), ed.page.clone(), ed.agent_motion.following())
        };
        assert_eq!(current(&rt), (Some(first.clone()), None, true));
        let (one, y) = rt.find("presence/first").expect("first agent");
        let (two, _) = rt.find("presence/second").expect("second agent");
        let (zoom, zy) = rt.find("zoom").expect("zoom");
        assert!(one < two && two < zoom && (y - zy).abs() < 1.);
        assert!(rt.find("follow/check").is_some_and(|(x, _)| x < two));
        rt.click("presence/second");
        rt.frame(0.016);
        assert_eq!(current(&rt), (Some(second.clone()), page.clone(), true));
        write(&first, None);
        rt.frame(0.25);
        assert_eq!(current(&rt), (Some(second.clone()), page.clone(), true));
        assert!(rt.find("follow/check").is_some_and(|(x, _)| x > two));
        rt.click("presence/second");
        rt.frame(0.25);
        write(&second, None);
        rt.frame(0.016);
        assert_eq!(current(&rt), (Some(second.clone()), page, false));
        assert!(rt.find("follow/check").is_none());
        rt.click("presence/first");
        rt.frame(0.016);
        assert_eq!(current(&rt), (Some(first), None, true));
        rt.click("zoom/out");
        rt.frame(0.016);
        assert!(!rt.state.editor().expect("editor").agent_motion.following());
    }

    #[test]
    fn the_skeleton_waits_for_the_camera_then_reveals_the_actual_children() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut rt = rune::Runtime::new(app, crate::view, (1200., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.016);
        rt.update(|app, tx| app.with_editor(|ed, db| {
            assert!(ed.viewport[2] > 0. && ed.viewport[3] > 0.);
            ed.set_camera([-10_000., 0.], 1.);
            ed.fitted = true;
            let plan = ed.doc.import_html(
                "<nav style='display:flex;width:600px;height:64px'><strong>Sheet</strong><button>Open</button></nav>",
                sheet_model::html::Target::Append { parent: None },
            ).expect("navbar");
            let nav = plan.roots[0].clone();
            db.apply(&ed.design.id, ed.revision(), &Transaction::new("Navbar", plan.operations), "Codex")
                .expect("agent edit");
            assert!(ed.reload_external(db));
            assert!(ed.agent_motion.reveal(&nav).is_some());
            assert!(ed.can_follow());
            assert!(ed.step_follow(tx), "camera {:?}, target {:?}", ed.pan, ed.displayed_rect(&nav));
            let arrival = ed.agent_motion.reveal.as_ref().expect("new layout").started;
            assert!(arrival > ed.agent_motion.glide.as_ref().expect("in flight").start);
            let alpha = ed.agent_motion.reveal(&nav).expect("navbar").clone();
            let child = ed.agent_motion.reveal(&ed.index.children(&nav)[0]).expect("logo").clone();
            ed.agent_motion.step(tx);
            assert_eq!(alpha.get(), 0., "do not spend the reveal off screen");
            ed.agent_motion.glide.as_mut().expect("glide").start -= Duration::from_secs(1);
            ed.step_follow(tx);
            ed.agent_motion.reveal.as_mut().expect("reveal").started = Instant::now() - Duration::from_millis(260);
            ed.agent_motion.step(tx);
            assert!(alpha.get() > child.get() && child.get() > 0.);
        }));
        rt.frame(0.016);
        assert!(rt.find("agent/skeleton/0").is_some());
        rt.update(|app, tx| {
            let motion = &mut app.editor_mut().expect("editor").agent_motion;
            motion.reveal.as_mut().expect("reveal").started -= Duration::from_secs(1);
            motion.step(tx);
            assert!(!motion.has_reveal());
        });
        rt.frame(0.25);
        assert!(rt.find("agent/skeleton/0").is_none());
    }

    #[test]
    fn a_finished_write_on_another_page_reaches_the_editor_with_its_reveal() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_page(db);
            let page = ed.page.clone();
            ed.set_page(None);
            ed.viewport = [0., 0., 1120., 740.];
            let plan = ed.doc.import_html(
                "<nav style='position:absolute;left:6000px;width:720px;height:64px'><button>Log in</button></nav>",
                sheet_model::html::Target::Append { parent: page.as_deref() },
            ).expect("navbar");
            let nav = plan.roots[0].clone();
            db.apply(&ed.design.id, ed.revision(), &Transaction::new("Navbar", plan.operations), "Claude")
                .expect("agent edit");
            assert!(ed.reload_external(db));
            assert_eq!(ed.page, page, "the session can finish between frames");
            assert!(ed.agent_on_page(&page, sheet_db::now_ms()));
            assert!(!ed.agent_on_page(&None, sheet_db::now_ms()));
            assert!(ed.agent_motion.reveal(&nav).is_some());
        });
    }

    #[test]
    fn wheel_and_pinch_pause_agent_motion_until_the_camera_settles() {
        use sheet_server::{Agent, AgentKind, presence::Intent};
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let design = app.editor().expect("open").design.id.clone();
        let presence = app.presence.clone();
        let agent = Agent { chat: None, session: "s".into(), kind: AgentKind::Claude, name: "Claude".into() };
        let start = || presence.begin(&design, &agent, "getSelection", &[], Some(Intent {
            page: None, target: Target::Canvas,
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
    fn a_frame_being_edited_wears_the_working_mark_at_its_right_edge() {
        use sheet_server::{Agent, AgentKind, presence::Intent};
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut ids = Vec::new();
        for (name, w) in [("Player / Mobile, with a name longer than its frame", 240.), ("Icon", 60.), ("Idle", 240.)] {
            app.with_editor(|ed, db| {
                ed.add_frame(db, w, 160., name);
                ids.push(ed.selected.clone().expect("frame"));
            });
        }
        let presence = app.presence.clone();
        let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
        rt.poll = Some(crate::poll);
        rt.frame(0.);
        rt.update(|app, tx| {
            let ed = app.editor_mut().expect("editor");
            ed.set_camera([40., 200.], 1.);
            ed.agent_motion.camera_input(tx);
            ed.selected = None;
            let codex = Agent { chat: None, session: "mark".into(), kind: AgentKind::Codex, name: "Codex".into() };
            let target = Target::Layers(ids[..2].to_vec());
            presence.begin(&ed.design.id, &codex, "writeHtml", &[], Some(Intent { page: None, target }));
        });
        rt.frame(0.016);
        rt.frame(0.25);
        let mark = |id: &str| rt.presented(&format!("dither/frame/{id}")).map(|m| m.0);
        let ed = rt.state.editor().expect("editor");
        for (id, size) in [(&ids[0], dither::RIBBON_SIZE), (&ids[1], [9., 9.])] {
            let [x, y, w, h] = mark(id).expect("working mark");
            assert_eq!([w, h], size);
            let [fx, fy, fw, _] = ed.displayed_rect(id).expect("frame");
            let [vx, vy, ..] = ed.viewport;
            let edge = [vx + ed.pan[0] + (fx + fw) * ed.zoom, vy + ed.pan[1] + fy * ed.zoom];
            assert!((x + w - edge[0]).abs() <= 1.5 && y + h < edge[1] && y > edge[1] - 20., "{:?} at {edge:?}", [x, y, w, h]);
        }
        assert!(mark(&ids[2]).is_none(), "an idle frame has no mark");
        let [x, _, w, _] = rt.presented(&format!("frame-label/{}", ids[0])).expect("name").0;
        assert!(x + w <= mark(&ids[0]).expect("working mark")[0], "the name runs under the mark");
    }

    #[test]
    fn the_camera_follows_a_write_off_screen_until_you_move_it() {
        use sheet_server::{Agent, AgentKind, presence::Intent};
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| ed.add_frame(db, 440., 320., "Window"));
        let presence = app.presence.clone();
        let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.02);
        rt.update(|app, tx| {
            let ed = app.editor_mut().expect("editor");
            let id = ed.selected.clone().expect("frame");
            let design = ed.design.id.clone();
            // Look far away from the frame.
            ed.set_camera([-40_000., -40_000.], 1.);
            let codex = Agent { chat: None, session: "follow".into(), kind: AgentKind::Codex, name: "Codex".into() };
            let intent = Intent { page: None, target: Target::Layers(vec![id.clone()]) };
            presence.begin(&design, &codex, "writeHtml", &[], Some(intent));
            assert!(ed.observe_agents(&presence, sheet_db::now_ms()));
            assert!(ed.agent_motion.following());
            assert_eq!(ed.agent_frames(sheet_db::now_ms()), vec![id.clone()]);
            assert!(ed.agent_on_page(&None, sheet_db::now_ms()));
            assert!(ed.step_follow(tx), "an off-screen write starts a flight");
            let glide = ed.agent_motion.glide.as_mut().expect("in flight");
            glide.start -= Duration::from_secs(2);
            ed.step_follow(tx);
            assert!(ed.agent_motion.glide.is_none(), "landed");
            let [x, y, w, h] = ed.displayed_rect(&id).expect("frame");
            let [sx, sy] = [x * ed.zoom + ed.pan[0], y * ed.zoom + ed.pan[1]];
            let [_, _, vw, vh] = ed.viewport;
            assert!(sx >= 0. && sy >= 0. && sx + w * ed.zoom <= vw && sy + h * ed.zoom <= vh, "the frame is in view");
            ed.agent_motion.camera_input(tx);
            assert!(!ed.agent_motion.following(), "your own pan pauses following");
            presence.finish(&design, &codex.session);
            ed.observe_agents(&presence, sheet_db::now_ms());
            assert!(ed.agent_motion.following(), "the next agent is followed again");
        });
    }

    #[test]
    fn following_goes_to_the_page_the_agent_writes_on() {
        use sheet_server::{Agent, AgentKind, presence::Intent};
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_page(db);
            ed.add_frame(db, 440., 320., "Elsewhere");
        });
        let presence = app.presence.clone();
        let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.02);
        rt.update(|app, tx| {
            let ed = app.editor_mut().expect("editor");
            let other = ed.page.clone();
            assert!(other.is_some(), "on the added page");
            let frame = ed.selected.clone().expect("frame");
            ed.set_page(None);
            let design = ed.design.id.clone();
            let codex = Agent { chat: None, session: "pages".into(), kind: AgentKind::Codex, name: "Codex".into() };
            // A read on the other page leaves you where you are.
            let read = Intent { page: None, target: Target::Layers(vec![frame.clone()]) };
            presence.begin(&design, &codex, "getComputedStyles", &[], Some(read));
            ed.observe_agents(&presence, sheet_db::now_ms());
            assert_eq!(ed.page, None);
            // A write there takes you along.
            let write = Intent { page: None, target: Target::Layers(vec![frame.clone()]) };
            presence.begin(&design, &codex, "writeHtml", &[], Some(write));
            assert!(ed.observe_agents(&presence, sheet_db::now_ms()));
            assert_eq!(ed.page, other, "following switched to the agent's page");
            assert!(ed.agent_motion.arrived.is_some(), "the page fades in");
            assert!(ed.agent_motion.trace.as_ref().is_some_and(|t| t.follows), "and the camera targets the frame");
            ed.step_follow(tx);
            // Paused, a write on another page leaves you put.
            ed.set_page(None);
            ed.agent_motion.camera_input(tx);
            presence.begin(&design, &codex, "applyWebTransaction", &[], Some(Intent {
                page: None, target: Target::Layers(vec![frame]),
            }));
            ed.observe_agents(&presence, sheet_db::now_ms());
            assert_eq!(ed.page, None, "a paused follow never changes the page");
        });
    }

    #[test]
    fn following_goes_to_a_page_the_agent_creates_or_writes_on_by_id() {
        use sheet_server::{Agent, AgentKind, presence::Intent};
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let presence = app.presence.clone();
        app.with_editor(|ed, db| {
            let design = ed.design.id.clone();
            let claude = Agent { chat: None, session: "new-page".into(), kind: AgentKind::Claude, name: "Claude".into() };
            // createPage names no page: the editor learns of it from the write.
            let call = presence.begin(&design, &claude, "createPage", &[], None);
            presence.complete(&design, call, true);
            ed.observe_agents(&presence, sheet_db::now_ms());
            assert!(ed.agent_motion.present());
            let (w, h) = ed.doc.page_box();
            let node = sheet_model::frames::page_node(sheet_model::frames::PageSpec {
                name: "Design System", order: 4096., width: w, height: h, background: None, open: true,
            });
            let page = node.id().to_owned();
            db.apply(&design, ed.revision(), &Transaction::new("Add page", vec![Operation::NodeInsert { node }]), "Claude")
                .expect("agent page");
            assert!(ed.reload_external(db));
            assert_eq!(ed.page.as_deref(), Some(page.as_str()), "the new page is shown");
            assert!(ed.agent_motion.arrived.is_some());
            // Back on Page 1, a completed writeHtml naming that page by id brings you there.
            ed.set_page(None);
            let write = presence.begin(&design, &claude, "writeHtml", &[], Some(Intent {
                page: Some(page.clone()), target: Target::Canvas,
            }));
            presence.complete(&design, write, true);
            ed.observe_agents(&presence, sheet_db::now_ms());
            assert_eq!(ed.page.as_deref(), Some(page.as_str()), "a finished write still leads");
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
        let codex = Agent { chat: None, session: "sheet_test".into(), kind: AgentKind::Codex, name: "Codex".into() };
        let intent = Intent { page: None, target: Target::Layers(vec![id.clone()]) };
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
                let read = Intent { page: None, target: Target::Layers(vec![child]) };
                presence.begin(&design, &codex, "getComputedStyles", &[], Some(read));
                assert!(ed.observe_agents(&presence, sheet_db::now_ms()));
                ed.agent_motion.step(tx);
                assert!(alpha.get() >= progress, "a following inspection cannot rewind an edit");
                let elsewhere = Intent { page: Some("another".into()), target: Target::Page };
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
        crate::workflow_tests::show_layers(&mut rt);
        rt.frame(0.016);
        assert!(rt.find("components/open").is_some());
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
                    db.recent_agent_edit(&design, ed.revision()).expect("author").as_deref(),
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
                db.apply(&design, ed.revision(), &change("#bce"), "Codex").expect("agent change");
                assert!(ed.reload_external(db));
                assert!(ed.agent_motion.trace.is_some());
                ed.agent_motion.reduced.set(true);
                ed.agent_motion.step(tx);
                db.apply(&design, ed.revision(), &change("#bcf"), "Codex").expect("agent change");
                assert!(ed.reload_external(db));
                assert!(ed.agent_motion.trace.is_none());
            })
        });
    }
}
