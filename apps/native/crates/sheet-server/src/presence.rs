//! Which agents are working in which design, for the editor's avatars and for each agent's
//! note about the others.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering};

/// How long a committed edit is relevant to another agent.
pub const CLAIM_MS: i64 = 30_000;
/// An agent with no call for this long has left.
pub const IDLE_MS: i64 = 5 * 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentKind {
    Claude,
    Codex,
    Grok,
    VsCode,
    Copilot,
    Opencode,
    Antigravity,
    Pi,
    Prime,
    Other,
}

impl AgentKind {
    pub fn from_client(name: &str) -> AgentKind {
        let n = name.to_ascii_lowercase();
        if n.split(|c: char| !c.is_ascii_alphanumeric()).next() == Some("pi") {
            // A substring match would also claim names such as "api".
            AgentKind::Pi
        } else if n.contains("prime-agent") || n.contains("prime agent") {
            AgentKind::Prime
        } else if n.contains("claude") {
            AgentKind::Claude
        } else if n.contains("codex") || n.contains("openai") {
            AgentKind::Codex
        } else if n.contains("grok") || n.contains("cursor") {
            // Grok Build was called Cursor, and its app may still say so.
            AgentKind::Grok
        } else if n.contains("copilot") {
            AgentKind::Copilot
        } else if n.contains("vscode") || n.contains("vs code") || n.contains("visual studio code") {
            AgentKind::VsCode
        } else if n.contains("opencode") {
            AgentKind::Opencode
        } else if n.contains("antigravity") || n.contains("gemini") {
            AgentKind::Antigravity
        } else {
            AgentKind::Other
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AgentKind::Claude => "Claude",
            AgentKind::Codex => "Codex",
            AgentKind::Grok => "Grok",
            AgentKind::VsCode => "VS Code",
            AgentKind::Copilot => "Copilot",
            AgentKind::Opencode => "OpenCode",
            AgentKind::Antigravity => "Antigravity",
            AgentKind::Pi => "Pi",
            AgentKind::Prime => "Prime",
            AgentKind::Other => "Agent",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    /// Non-secret attribution held by each in-flight request, including
    /// after a client disconnects or hands the server to another process.
    pub chat: Option<String>,
    pub session: String,
    pub kind: AgentKind,
    pub name: String,
}

/// A canvas location known before a tool executes. Claims retained for other
/// agents are deliberately separate from the current request's visual target.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Layers(Vec<String>),
    Frame(FramePlacement),
    Page,
    Canvas,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FramePlacement {
    pub left: Option<f64>,
    pub top: Option<f64>,
    pub width: f64,
    pub height: f64,
    pub outset: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Intent {
    pub page: Option<String>,
    pub target: Target,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Running,
    Complete,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub agent: Agent,
    pub tool: String,
    pub node_ids: Vec<String>,
    pub at_ms: i64,
    pub call: u64,
    pub phase: Phase,
    pub intent: Option<Intent>,
}

pub type Badge = Arc<Activity>;

/// Transient playback state from the focused editor.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayState {
    pub design_id: String,
    pub frame_id: String,
    pub hovered_node_id: Option<String>,
    pub focused_node_id: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Commit {
    pub revision: i64,
    pub nodes: Vec<String>,
}

#[derive(Clone)]
struct Edit {
    session: String,
    at_ms: i64,
    commit: Commit,
}

struct Running {
    session: String,
    prior_at_ms: Option<i64>,
    claimed: bool,
}

struct PendingUpload {
    badge: Badge,
    // Only uploads already in flight when a preview retires can carry its claims.
    started_with_badge: bool,
    /// Claims withdrawn when unrelated activity replaced the retired badge. While set, this
    /// upload no longer owns a badge; committing only restores them, with their original times.
    withdrawn: Option<Vec<Edit>>,
}

#[derive(Default)]
struct Room {
    badges: Vec<Badge>,
    // A keyed upload is activity only if it commits a new asset.
    pending_uploads: HashMap<u64, PendingUpload>,
    edits: Vec<Edit>,
    /// Calls that began and have not concluded, by session. A call's edits count as
    /// claims only while it is here: finishWork and disconnect drop it.
    running: HashMap<u64, Running>,
}

impl Room {
    fn empty(&self) -> bool {
        self.badges.is_empty() && self.pending_uploads.is_empty()
    }

    fn publish(&mut self, next: Badge, carry_claims: bool) -> Option<i64> {
        let session = &next.agent.session;
        let retired: Vec<Edit> = if carry_claims || self.badges.iter().any(|a| a.agent.session == *session) {
            Vec::new()
        } else {
            self.edits.extract_if(.., |e| e.session == *session).collect()
        };
        self.pending_uploads.retain(|&id, a| {
            if a.badge.agent.session != *session || id > next.call || a.withdrawn.is_some() { return true; }
            if !a.started_with_badge || retired.is_empty() { return false; }
            a.withdrawn = Some(retired.clone());
            true
        });
        let slot = self.badges.iter_mut().find(|a| a.agent.session == next.agent.session);
        let prior_at_ms = slot.as_ref().map(|a| a.at_ms);
        if let Some(slot) = slot {
            *slot = next;
        } else {
            self.badges.push(next);
        }
        prior_at_ms
    }

    fn expire(&mut self, now: i64) {
        self.pending_uploads.retain(|_, a| now - a.badge.at_ms < IDLE_MS);
        self.badges.retain(|a| now - a.at_ms < IDLE_MS);
        self.edits.retain(|e| now - e.at_ms < CLAIM_MS);
        let badges = &self.badges;
        self.running.retain(|_, run| badges.iter().any(|a| a.agent.session == run.session));
    }

    fn retire_badge(&mut self, session: &str) {
        self.badges.retain(|a| a.agent.session != session);
        self.clear_unowned_edits(session);
    }

    // A pending upload may publish a new badge. Keep the original claim timestamps
    // until the last upload settles or the claims expire.
    fn clear_unowned_edits(&mut self, session: &str) {
        if self.edits.is_empty() { return; }
        if !self.badges.iter().any(|a| a.agent.session == session)
            && !self.pending_uploads.values().any(|a| a.started_with_badge && a.withdrawn.is_none() && a.badge.agent.session == session)
        {
            self.edits.retain(|e| e.session != session);
        }
    }

    fn remove(&mut self, session: &str) {
        self.pending_uploads.retain(|_, a| a.badge.agent.session != session);
        self.retire_badge(session);
        self.running.retain(|_, run| run.session != session);
    }

    /// Records a committed edit once, so a later writer sees it whatever order calls conclude in.
    fn claim(&mut self, session: &str, now: i64, commit: &Commit) {
        let known = self.edits.iter().any(|e| {
            e.session == session && e.commit.revision == commit.revision
        });
        if !known {
            self.edits.push(Edit { session: session.to_owned(), at_ms: now, commit: commit.clone() });
        }
    }

    fn crossings(&self, session: &str, commit: &Commit) -> Vec<String> {
        let mut hits = BTreeMap::<&str, Vec<&str>>::new();
        let nodes: HashSet<_> = commit.nodes.iter().map(String::as_str).collect();
        for edit in &self.edits {
            if edit.session == session || edit.commit.revision >= commit.revision {
                continue;
            }
            let Some(other) = self.badges.iter().find(|a| a.agent.session == edit.session) else { continue };
            for id in &edit.commit.nodes {
                if nodes.contains(id.as_str()) {
                    let ids = hits.entry(&other.agent.name).or_default();
                    if ids.len() < 8 && !ids.contains(&id.as_str()) { ids.push(id); }
                }
            }
        }
        hits.into_iter().map(|(name, ids)| format!("{name} edited {}", ids.join(", "))).collect()
    }
}

type Activities = HashMap<String, Room>;

#[derive(Default)]
struct Active {
    designs: Activities,
    sessions: std::sync::Weak<Mutex<crate::Sessions>>,
    #[cfg(not(target_arch = "wasm32"))]
    server: Option<Arc<crate::ServerHandle>>,
    sweep_at: i64,
}

/// Shared between the server threads and the editor.
#[derive(Clone, Default)]
pub struct Presence {
    inner: Arc<Mutex<Active>>,
    play: Arc<Mutex<Option<PlayState>>>,
    wake: Arc<OnceLock<Box<dyn Fn() + Send + Sync>>>,
    commits: Arc<Mutex<()>>,
}

impl Presence {
    pub(super) fn watch_sessions(&self, sessions: &Arc<Mutex<crate::Sessions>>) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).sessions = Arc::downgrade(sessions);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn sessions(&self) -> Option<Arc<Mutex<crate::Sessions>>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).sessions.upgrade()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn attach_server(&self, handle: Arc<crate::ServerHandle>) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).server = Some(handle);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn take_server(&self) -> Option<Arc<crate::ServerHandle>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).server.take()
    }

    pub fn connected_clients(&self, now: i64) -> HashSet<AgentKind> {
        let registry = self.inner.lock().unwrap_or_else(|e| e.into_inner()).sessions.upgrade();
        let Some(registry) = registry else { return HashSet::new() };
        let sessions = registry.lock().unwrap_or_else(|e| e.into_inner());
        sessions.active.values()
            .filter(|s| matches!(s.participation, crate::Participation::Established) && now.saturating_sub(s.last_seen) < IDLE_MS)
            .map(|s| s.agent.kind)
            .collect()
    }

    pub fn next_expiry(&self, design: Option<&str>, clients: bool, now: i64) -> Option<i64> {
        let active = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let badges = design.and_then(|id| active.designs.get(id)).into_iter()
            .flat_map(|room| &room.badges).map(|a| a.at_ms.saturating_add(IDLE_MS))
            .filter(|&at| at > now).min();
        let sessions = clients.then(|| active.sessions.upgrade()).flatten();
        drop(active);
        let Some(sessions) = sessions else { return badges };
        let sessions = sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.active.values()
            .filter(|s| matches!(s.participation, crate::Participation::Established))
            .map(|s| s.last_seen.saturating_add(IDLE_MS))
            .filter(|&at| at > now).chain(badges).min()
    }

    pub fn on_change(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.wake.set(Box::new(wake));
    }

    pub(crate) fn changed(&self) {
        if let Some(wake) = self.wake.get() { wake(); }
    }

    pub fn publish_play(&self, state: Option<PlayState>) {
        *self.play.lock().unwrap_or_else(|poison| poison.into_inner()) = state;
    }

    pub fn play(&self) -> Option<PlayState> {
        self.play.lock().unwrap_or_else(|poison| poison.into_inner()).clone()
    }

    fn with<R>(&self, now: Option<i64>, f: impl FnOnce(&mut Activities) -> R) -> R {
        let mut active = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // Clients can disappear without a DELETE. Reclaim old claims even if
        // nobody opens that design again, without a cleanup thread or timer.
        if let Some(now) = now && now >= active.sweep_at {
            active.designs.retain(|_, room| {
                room.expire(now);
                !room.empty()
            });
            active.sweep_at = now.saturating_add(CLAIM_MS);
        }
        f(&mut active.designs)
    }

    /// Announce intent before any expensive layout, rendering or database work.
    pub fn begin(&self, design: &str, agent: &Agent, tool: &str, nodes: &[String], intent: Option<Intent>) -> u64 {
        let call = self.enter(design, agent, tool, nodes, intent, false);
        self.changed();
        call
    }

    /// `begin` without notifying observers, for callers holding locks an observer may take.
    pub(crate) fn enter(&self, design: &str, agent: &Agent, tool: &str, nodes: &[String], intent: Option<Intent>, keyed_upload: bool) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let now = sheet_db::now_ms();
        self.with(Some(now), |map| {
            let call = NEXT.fetch_add(1, Ordering::Relaxed);
            let room = match map.get_mut(design) {
                Some(room) => room,
                None => map.entry(design.to_owned()).or_default(),
            };
            room.expire(now);
            let next = Arc::new(Activity {
                agent: agent.clone(), tool: tool.to_owned(), node_ids: nodes.to_vec(), at_ms: now, call, phase: Phase::Running, intent,
            });
            if keyed_upload {
                let started_with_badge = room.badges.iter().any(|a| a.agent.session == agent.session);
                room.pending_uploads.insert(call, PendingUpload { badge: next, started_with_badge, withdrawn: None });
            } else {
                let prior_at_ms = room.publish(next, false);
                room.running.insert(call, Running { session: agent.session.clone(), prior_at_ms, claimed: false });
            }
            call
        })
    }

    /// Held from a write's database commit until its claim is registered, so claims
    /// appear in commit order before any later writer checks for overlaps.
    pub(crate) fn committing(&self) -> std::sync::MutexGuard<'_, ()> {
        self.commits.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Registers a committed edit while its call is still running in the design.
    pub(crate) fn claim(&self, design: &str, call: u64, commit: &Commit) {
        if commit.nodes.is_empty() { return; }
        let now = sheet_db::now_ms();
        self.with(Some(now), |map| {
            let Some(room) = map.get_mut(design) else { return };
            if let Some(run) = room.running.get_mut(&call) {
                run.claimed = true;
                let session = run.session.clone();
                room.claim(&session, now, commit);
            }
        });
    }

    /// Calls can overlap. A late completion must never retire a newer action or
    /// bring back a disconnected session.
    pub fn complete(&self, design: &str, call: u64, success: bool) {
        self.conclude(design, Some(call), success, false, None);
    }

    pub(crate) fn conclude(&self, design: &str, call: Option<u64>, success: bool, inactive: bool, commit: Option<Commit>) -> Vec<String> {
        let now = sheet_db::now_ms();
        let commit = commit.filter(|c| success && !inactive && !c.nodes.is_empty());
        let (changed, crossed) = self.with(Some(now), |map| {
            let Some(room) = map.get_mut(design) else { return (false, Vec::new()) };
            room.expire(now);
            if room.empty() {
                map.remove(design);
                return (false, Vec::new());
            }
            let Some(call) = call else {
                return (false, commit.map_or_else(Vec::new, |c| room.crossings("", &c)));
            };
            if let Some(mut upload) = room.pending_uploads.remove(&call) {
                if !success || inactive {
                    room.clear_unowned_edits(&upload.badge.agent.session);
                    if room.empty() { map.remove(design); }
                    return (false, Vec::new());
                }
                if let Some(edits) = upload.withdrawn {
                    // Without a badge the session has retired again, and so have its claims.
                    if room.badges.iter().any(|a| a.agent.session == upload.badge.agent.session) {
                        for edit in edits.iter().filter(|e| now - e.at_ms < CLAIM_MS) {
                            room.claim(&edit.session, edit.at_ms, &edit.commit);
                        }
                    }
                    if room.empty() { map.remove(design); }
                    return (false, Vec::new());
                }
                let badge = Arc::make_mut(&mut upload.badge);
                badge.phase = Phase::Complete;
                badge.at_ms = now;
                room.publish(upload.badge, upload.started_with_badge);
                return (true, Vec::new());
            }
            let Some(Running { session, prior_at_ms, claimed }) = room.running.remove(&call) else { return (false, Vec::new()) };
            // A newer call from the same session may own the badge; this call's
            // committed edit still counts, but the badge stays the newer call's.
            let badge = room.badges.iter_mut().find(|a| a.call == call && a.phase == Phase::Running).map(|a| {
                let a = Arc::make_mut(a);
                a.phase = if success { Phase::Complete } else { Phase::Failed };
                a.at_ms = if inactive { prior_at_ms.unwrap_or(now) } else { now };
                if inactive || !success {
                    a.node_ids.clear();
                    a.intent = None;
                }
                if let Some(commit) = &commit { a.node_ids = commit.nodes.iter().take(8).cloned().collect(); }
            });
            let changed = badge.is_some();
            let Some(commit) = commit else { return (changed, Vec::new()) };
            // Rendering can outlast CLAIM_MS. Never restart a claim made at commit time.
            if !claimed { room.claim(&session, now, &commit); }
            (changed, room.crossings(&session, &commit))
        });
        if changed { self.changed(); }
        crossed
    }

    /// A final preview may finish after a new call took the same session's badge.
    /// Retire only this call, and never interrupt an overlapping edit.
    pub(crate) fn finish_if_current(&self, design: &str, call: u64) {
        let removed = self.with(None, |map| {
            let Some(room) = map.get_mut(design) else { return false };
            let Some(badge) = room.badges.iter().find(|a| a.call == call) else { return false };
            if room.running.values().any(|run| run.session == badge.agent.session) { return false; }
            let session = badge.agent.session.clone();
            // A newer keyed upload has no badge until it commits.
            room.retire_badge(&session);
            if room.empty() { map.remove(design); }
            true
        });
        if removed { self.changed(); }
    }

    pub fn finish(&self, design: &str, session: &str) {
        self.with(None, |map| {
            if let Some(room) = map.get_mut(design) {
                room.remove(session);
                if room.empty() { map.remove(design); }
            }
        });
        self.changed();
    }

    #[cfg(test)]
    pub(crate) fn disconnect(&self, session: &str) {
        self.leave(session);
        self.changed();
    }

    /// `disconnect` without notifying observers.
    pub(crate) fn leave(&self, session: &str) {
        self.with(None, |map| map.retain(|_, room| {
            room.remove(session);
            !room.empty()
        }));
    }

    pub fn refresh_badges(&self, design: &str, now: i64, badges: &mut Vec<Badge>) -> bool {
        self.with(Some(now), |map| {
            let active = map.get(design).into_iter().flat_map(|room| &room.badges).filter(|a| now - a.at_ms < IDLE_MS);
            if active.clone().map(Arc::as_ptr).eq(badges.iter().map(Arc::as_ptr)) {
                return false;
            }
            badges.clear();
            badges.extend(active.cloned());
            true
        })
    }

    /// Agents present in `design` now.
    pub fn in_design(&self, design: &str, now: i64) -> Vec<Arc<Activity>> {
        self.with(Some(now), |map| map.get(design).map(|room| room.badges.iter().filter(|a| now - a.at_ms < IDLE_MS).cloned().collect()).unwrap_or_default())
    }

    /// Checks whether any active agent across `designs` satisfies `pred` under one lock
    /// with zero heap allocations.
    pub fn any_matching(&self, designs: &[String], now: i64, mut pred: impl FnMut(&Activity) -> bool) -> bool {
        self.with(Some(now), |map| {
            designs.iter().any(|id| {
                map.get(id).is_some_and(|room| room.badges.iter().any(|a| now - a.at_ms < IDLE_MS && pred(a)))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pi_is_recognised_by_its_whole_name() {
        for name in ["pi", "Pi", "Pi 2", "pi-coding-agent", "pi-claude", "pi-codex"] {
            assert_eq!(AgentKind::from_client(name), AgentKind::Pi, "{name}");
        }
        assert_eq!(AgentKind::from_client("github-copilot"), AgentKind::Copilot);
        for name in ["api", "pipeline", "raspberry-pi", ""] {
            assert_eq!(AgentKind::from_client(name), AgentKind::Other, "{name}");
        }
    }

    #[test]
    fn grok_build_and_prime_agent_are_recognised() {
        for name in ["grok-build", "grok-cli", "Grok", "cursor-vscode", "Cursor"] {
            assert_eq!(AgentKind::from_client(name), AgentKind::Grok, "{name}");
        }
        assert_eq!(AgentKind::from_client("prime-agent"), AgentKind::Prime);
        for name in ["primer", "groq"] {
            assert_eq!(AgentKind::from_client(name), AgentKind::Other, "{name}");
        }
    }

    #[test]
    fn idle_deadlines_exist_only_for_visible_badges_or_clients() {
        let presence = Presence::default();
        let server = crate::Shared::new(Default::default(), presence.clone());
        let agent = server.sessions.lock().expect("sessions").add("one", AgentKind::Codex);
        let now = sheet_db::now_ms();
        assert!(presence.next_expiry(None, false, now).is_none());
        assert!(presence.next_expiry(None, true, now).is_some());
        presence.begin("doc", &agent, "getSelection", &[], None);
        let deadline = presence.next_expiry(Some("doc"), false, now).expect("badge");
        assert!(deadline >= now + IDLE_MS);
        assert!(presence.next_expiry(Some("other"), false, now).is_none());
        assert!(presence.next_expiry(Some("doc"), true, deadline).is_none());
    }

    #[test]
    fn connected_clients_are_distinct_from_design_activity() {
        let presence = Presence::default();
        let server = crate::Shared::new(Default::default(), presence.clone());
        let agent = server.sessions.lock().expect("sessions").add("one", AgentKind::Codex);
        let now = sheet_db::now_ms();
        assert_eq!(presence.connected_clients(now), HashSet::from([AgentKind::Codex]));
        assert!(presence.in_design("d", now).is_empty());
        presence.begin("d", &agent, "getTreeSummary", &[], None);
        presence.finish("d", "one");
        assert!(presence.in_design("d", now).is_empty());
        assert_eq!(presence.connected_clients(now), HashSet::from([AgentKind::Codex]));
        assert!(presence.connected_clients(now + IDLE_MS).is_empty());
        assert!(server.disconnect("one"));
        assert!(presence.connected_clients(now).is_empty());
    }

    #[test]
    fn idle_client_reconnects_on_replay_without_reviving_a_design_badge() {
        let presence = Presence::default();
        let server = crate::Shared::new(Default::default(), presence.clone());
        let mut sessions = server.sessions.lock().unwrap();
        sessions.add("one", AgentKind::Codex);
        sessions.active.get_mut("one").unwrap().last_seen = sheet_db::now_ms() - IDLE_MS;
        drop(sessions);
        assert!(presence.connected_clients(sheet_db::now_ms()).is_empty());

        let seen = Arc::new(Mutex::new(Vec::new()));
        let (observer, log) = (presence.clone(), seen.clone());
        presence.on_change(move || log.lock().unwrap().push(observer.connected_clients(sheet_db::now_ms())));
        for _ in 0..2 {
            let agent = server.agent("one").unwrap();
            let call = server.begin_call(&agent, "d", "uploadAsset", &[], None, true);
            presence.conclude("d", call, true, true, None);
        }
        assert_eq!(*seen.lock().unwrap(), vec![HashSet::from([AgentKind::Codex])]);
        assert!(presence.in_design("d", sheet_db::now_ms()).is_empty());
    }

    #[test]
    fn final_preview_retires_its_badge_but_preserves_newer_uploads() {
        let presence = Presence::default();
        let server = crate::Shared::new(Default::default(), presence.clone());
        let agent = server.sessions.lock().unwrap().add("one", AgentKind::Codex);
        for (success, replay) in [(true, false), (true, true), (false, false)] {
            let preview = presence.begin("d", &agent, "writeHtml", &[], None);
            let upload = server.begin_call(&agent, "d", "uploadAsset", &[], None, true).unwrap();
            presence.complete("d", preview, true);
            presence.finish_if_current("d", preview);
            assert!(presence.in_design("d", sheet_db::now_ms()).is_empty());
            presence.conclude("d", Some(upload), success, replay, None);
            let badges = presence.in_design("d", sheet_db::now_ms());
            if success && !replay {
                assert_eq!(badges.len(), 1);
                assert_eq!(badges[0].call, upload);
                assert_eq!(badges[0].phase, Phase::Complete);
            } else {
                assert!(badges.is_empty());
            }
        }
    }

    #[test]
    fn preview_claim_survives_only_if_an_overlapping_upload_commits() {
        for (success, replay) in [(true, false), (true, true), (false, false)] {
            let presence = Presence::default();
            let server = crate::Shared::new(Default::default(), presence.clone());
            let agent = server.sessions.lock().unwrap().add("one", AgentKind::Codex);
            let other = server.sessions.lock().unwrap().add("two", AgentKind::Claude);
            let edit = |revision| Some(Commit { revision, nodes: vec!["x".into()] });
            let writer = presence.begin("d", &other, "writeHtml", &[], None);
            let preview = presence.begin("d", &agent, "writeHtml", &[], None);
            let start = || server.begin_call(&agent, "d", "uploadAsset", &[], None, true).unwrap();
            let upload = start();
            let duplicate = start();
            presence.conclude("d", Some(preview), true, false, edit(1));
            presence.finish_if_current("d", preview);
            presence.conclude("d", Some(duplicate), true, true, None);
            presence.conclude("d", Some(upload), success, replay, None);
            if !success || replay {
                // A later, unrelated call must not revive a retired claim.
                presence.complete("d", start(), true);
            }
            let warnings = presence.conclude("d", Some(writer), true, false, edit(2));
            if success && !replay {
                assert_eq!(warnings, vec!["Codex edited x"]);
            } else {
                assert!(warnings.is_empty());
            }
        }
    }

    #[test]
    fn a_slow_preview_cannot_renew_an_expired_claim_through_an_upload() {
        let presence = Presence::default();
        let server = crate::Shared::new(Default::default(), presence.clone());
        let agent = server.sessions.lock().unwrap().add("one", AgentKind::Codex);
        let preview = presence.begin("d", &agent, "writeHtml", &[], None);
        let edit = |revision| Commit { revision, nodes: vec!["x".into()] };
        presence.claim("d", preview, &edit(1));
        let upload = server.begin_call(&agent, "d", "uploadAsset", &[], None, true).unwrap();
        presence.with(None, |map| map.get_mut("d").unwrap().edits[0].at_ms -= CLAIM_MS);
        presence.conclude("d", Some(preview), true, false, Some(edit(1)));
        presence.finish_if_current("d", preview);
        presence.complete("d", upload, true);
        assert!(presence.conclude("d", None, true, false, Some(edit(2))).is_empty());
    }

    #[test]
    fn unrelated_activity_cannot_revive_a_preview_claim_before_replay_settles() {
        for keyed in [false, true] {
            let presence = Presence::default();
            let server = crate::Shared::new(Default::default(), presence.clone());
            let agent = server.sessions.lock().unwrap().add("one", AgentKind::Codex);
            let preview = presence.begin("d", &agent, "writeHtml", &[], None);
            let upload = || server.begin_call(&agent, "d", "uploadAsset", &[], None, true).unwrap();
            let replay = upload();
            let edit = |revision| Some(Commit { revision, nodes: vec!["x".into()] });
            presence.conclude("d", Some(preview), true, false, edit(1));
            presence.finish_if_current("d", preview);
            let new_call = if keyed { upload() } else { presence.begin("d", &agent, "listPages", &[], None) };
            presence.complete("d", new_call, true);
            presence.conclude("d", Some(replay), true, true, None);
            assert!(presence.conclude("d", None, true, false, edit(2)).is_empty());
        }
    }

    #[test]
    fn an_overlapping_upload_restores_claims_withdrawn_by_unrelated_activity() {
        for age in [0, CLAIM_MS] {
            let presence = Presence::default();
            let server = crate::Shared::new(Default::default(), presence.clone());
            let agent = server.sessions.lock().unwrap().add("one", AgentKind::Codex);
            let edit = |revision| Some(Commit { revision, nodes: vec!["x".into()] });
            let preview = presence.begin("d", &agent, "writeHtml", &[], None);
            let upload = server.begin_call(&agent, "d", "uploadAsset", &[], None, true).unwrap();
            presence.conclude("d", Some(preview), true, false, edit(1));
            presence.finish_if_current("d", preview);
            let newer = presence.begin("d", &agent, "listPages", &[], None);
            presence.complete("d", newer, true);
            assert!(presence.conclude("d", None, true, false, edit(2)).is_empty());
            presence.with(None, |map| {
                let pending = map.get_mut("d").unwrap().pending_uploads.get_mut(&upload).unwrap();
                pending.withdrawn.as_mut().unwrap()[0].at_ms -= age;
            });
            presence.complete("d", upload, true);
            assert_eq!(presence.in_design("d", sheet_db::now_ms())[0].call, newer);
            let warnings = presence.conclude("d", None, true, false, edit(2));
            assert_eq!(warnings.is_empty(), age == CLAIM_MS);
        }
    }

    #[test]
    fn established_upload_replay_does_not_wake_badge_observers() {
        let presence = Presence::default();
        let server = crate::Shared::new(Default::default(), presence.clone());
        let agent = server.sessions.lock().unwrap().add("one", AgentKind::Codex);
        let wakes = Arc::new(AtomicU64::new(0));
        let counter = wakes.clone();
        presence.on_change(move || { counter.fetch_add(1, Ordering::Relaxed); });
        let start = || server.begin_call(&agent, "d", "uploadAsset", &[], None, true).unwrap();
        presence.conclude("d", Some(start()), true, true, None);
        presence.with(None, |map| assert!(!map.contains_key("d")));
        presence.complete("d", start(), false);
        presence.with(None, |map| assert!(!map.contains_key("d")));
        for (success, replay) in [(false, false), (true, true)] {
            let call = start();
            // Expire the upload between global sweeps.
            presence.with(None, |map| {
                let pending = map.get_mut("d").unwrap().pending_uploads.get_mut(&call).unwrap();
                Arc::make_mut(&mut pending.badge).at_ms -= IDLE_MS;
            });
            presence.conclude("d", Some(call), success, replay, None);
            presence.with(None, |map| assert!(!map.contains_key("d")));
        }
        assert_eq!(wakes.load(Ordering::Relaxed), 0);
        presence.complete("d", start(), true);
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn keyed_uploads_respect_newer_activity_and_session_lifetime() {
        let presence = Presence::default();
        let server = crate::Shared::new(Default::default(), presence.clone());
        let agent = server.sessions.lock().unwrap().add("helper", AgentKind::Other);
        let start = || server.begin_call(&agent, "d", "uploadAsset", &[], None, true);
        let badges = || presence.in_design("d", sheet_db::now_ms());
        assert!(start().is_none(), "one-shot helper");
        let slow = start().unwrap();
        assert!(badges().is_empty());
        let newer = presence.begin("d", &agent, "listPages", &[], None);
        presence.complete("d", newer, true);
        presence.complete("d", slow, true);
        assert_eq!(badges()[0].call, newer);
        let failed = start().unwrap();
        presence.complete("d", failed, false);
        assert_eq!(badges()[0].call, newer);
        presence.finish_if_current("d", newer);
        assert!(badges().is_empty());
        let slow = start().unwrap();
        presence.finish("d", "helper");
        presence.complete("d", slow, true);
        assert!(badges().is_empty());
        let first = start().unwrap();
        let second = start().unwrap();
        presence.conclude("d", Some(second), true, true, None);
        presence.complete("d", first, true);
        assert_eq!(badges()[0].call, first);
        let slow = start().unwrap();
        assert!(server.disconnect("helper"));
        presence.complete("d", slow, true);
        assert!(badges().is_empty());
    }

    #[test]
    fn observers_can_read_connected_clients_when_a_tool_starts_or_a_session_leaves() {
        let presence = Presence::default();
        let server = crate::Shared::new(Default::default(), presence.clone());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (observer, log) = (presence.clone(), seen.clone());
        presence.on_change(move || log.lock().expect("log").push(observer.connected_clients(sheet_db::now_ms()).len()));
        let agent = server.sessions.lock().expect("sessions").add("one", AgentKind::Codex);
        assert!(server.begin_call(&agent, "d", "writeHtml", &[], None, false).is_some());
        assert!(server.disconnect("one"));
        assert_eq!(*seen.lock().expect("log"), vec![1, 0]);
    }

    #[test]
    fn inactive_replays_do_not_renew_badge_timestamp() {
        let presence = Presence::default();
        let agent = Agent { chat: None, session: "one".into(), kind: AgentKind::Codex, name: "Codex".into() };
        let first = presence.begin("doc", &agent, "uploadAsset", &[], None);
        presence.complete("doc", first, true);
        let prior = sheet_db::now_ms() - 60_000;
        presence.with(None, |map| {
            let badge = &mut map.get_mut("doc").expect("room").badges[0];
            Arc::make_mut(badge).at_ms = prior;
        });

        let replay = presence.begin("doc", &agent, "uploadAsset", &[], None);
        presence.conclude("doc", Some(replay), true, true, None);
        let badges = presence.in_design("doc", sheet_db::now_ms());
        assert_eq!(badges.len(), 1);
        assert_eq!(badges[0].at_ms, prior);

        let active = presence.begin("doc", &agent, "uploadAsset", &[], None);
        presence.conclude("doc", Some(active), true, false, None);
        let badges = presence.in_design("doc", sheet_db::now_ms());
        assert!(badges[0].at_ms > prior);
    }

}
