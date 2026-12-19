//! Which agents are working in which design, for the editor's avatars and for each agent's
//! note about the others.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering};

/// How long an agent's last touch claims its nodes against another agent.
pub const CLAIM_MS: i64 = 30_000;
/// An agent with no call for this long has left.
pub const IDLE_MS: i64 = 5 * 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentKind {
    Claude,
    Codex,
    Cursor,
    VsCode,
    Copilot,
    Opencode,
    Antigravity,
    Other,
}

impl AgentKind {
    pub fn from_client(name: &str) -> AgentKind {
        let n = name.to_ascii_lowercase();
        if n.contains("claude") {
            AgentKind::Claude
        } else if n.contains("codex") || n.contains("openai") {
            AgentKind::Codex
        } else if n.contains("cursor") {
            AgentKind::Cursor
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
            AgentKind::Cursor => "Cursor",
            AgentKind::VsCode => "VS Code",
            AgentKind::Copilot => "Copilot",
            AgentKind::Opencode => "OpenCode",
            AgentKind::Antigravity => "Antigravity",
            AgentKind::Other => "Agent",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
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

impl FramePlacement {
    /// The server and the editor use exactly the same slot, including the
    /// space reserved for a device bezel and the bounds of a fixed page.
    pub fn position(&self, doc: &sheet_model::Document, page: &Option<String>) -> Result<(f64, f64), String> {
        if let Some(id) = page.as_deref().filter(|_| doc.is_bounded_page(page)) {
            doc.bounded_frame_spot(id, self.width, self.height, self.left, self.top)
        } else {
            let (x, y) = doc.free_frame_spot_with_outset(page.as_deref(), self.outset);
            Ok((self.left.unwrap_or(x), self.top.unwrap_or(y)))
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Intent {
    pub draft: Option<String>,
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
    pub draft_id: Option<String>,
    pub frame_id: String,
    pub hovered_node_id: Option<String>,
    pub focused_node_id: Option<String>,
}

type Activities = HashMap<String, Vec<Arc<Activity>>>;

#[derive(Default)]
struct Active {
    designs: Activities,
    sweep_at: i64,
}

/// Shared between the server threads and the editor.
#[derive(Clone, Default)]
pub struct Presence {
    inner: Arc<Mutex<Active>>,
    play: Arc<Mutex<Option<PlayState>>>,
    wake: Arc<OnceLock<Box<dyn Fn() + Send + Sync>>>,
}

impl Presence {
    pub fn on_change(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.wake.set(Box::new(wake));
    }

    fn changed(&self) {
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
            active.designs.retain(|_, list| {
                list.retain(|a| now - a.at_ms < IDLE_MS);
                !list.is_empty()
            });
            active.sweep_at = now.saturating_add(CLAIM_MS);
        }
        f(&mut active.designs)
    }

    /// Announce intent before any expensive layout, rendering or database work.
    pub fn begin(&self, design: &str, agent: &Agent, tool: &str, nodes: &[String], intent: Option<Intent>) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let call = NEXT.fetch_add(1, Ordering::Relaxed);
        let now = sheet_db::now_ms();
        self.with(Some(now), |map| {
            let list = match map.get_mut(design) {
                Some(list) => list,
                None => map.entry(design.to_owned()).or_default(),
            };
            list.retain(|a| now - a.at_ms < IDLE_MS);
            let slot = list.iter_mut().find(|a| a.agent.session == agent.session);
            let node_ids = if nodes.is_empty() {
                slot.as_deref().map(|a| a.node_ids.clone()).unwrap_or_default()
            } else {
                nodes.to_vec()
            };
            let next = Arc::new(Activity {
                agent: agent.clone(), tool: tool.to_owned(), node_ids, at_ms: now, call, phase: Phase::Running, intent,
            });
            if let Some(slot) = slot { *slot = next; } else { list.push(next); }
        });
        self.changed();
        call
    }

    /// Calls can overlap. A late completion must never retire a newer action or
    /// bring back a disconnected session.
    pub fn complete(&self, design: &str, call: u64, success: bool) {
        let changed = self.with(None, |map| {
            let Some(a) = map.get_mut(design).and_then(|list| list.iter_mut().find(|a| a.call == call)) else {
                return false;
            };
            let a = Arc::make_mut(a);
            a.phase = if success { Phase::Complete } else { Phase::Failed };
            a.at_ms = sheet_db::now_ms();
            true
        });
        if changed { self.changed(); }
    }

    pub fn finish(&self, design: &str, session: &str) {
        self.with(None, |map| {
            if let Some(list) = map.get_mut(design) {
                list.retain(|a| a.agent.session != session);
                if list.is_empty() { map.remove(design); }
            }
        });
        self.changed();
    }

    pub(crate) fn disconnect(&self, session: &str) {
        self.with(None, |map| map.retain(|_, list| {
            list.retain(|a| a.agent.session != session);
            !list.is_empty()
        }));
        self.changed();
    }

    pub fn refresh_badges(&self, design: &str, now: i64, badges: &mut Vec<Badge>) -> bool {
        self.with(Some(now), |map| {
            let active = map.get(design).into_iter().flatten().filter(|a| now - a.at_ms < IDLE_MS);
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
        self.with(Some(now), |map| map.get(design).map(|l| l.iter().filter(|a| now - a.at_ms < IDLE_MS).cloned().collect()).unwrap_or_default())
    }

    /// Checks whether any active agent across `designs` satisfies `pred` under one lock
    /// with zero heap allocations.
    pub fn any_matching(&self, designs: &[String], now: i64, mut pred: impl FnMut(&Activity) -> bool) -> bool {
        self.with(Some(now), |map| {
            designs.iter().any(|id| {
                map.get(id).is_some_and(|list| list.iter().any(|a| now - a.at_ms < IDLE_MS && pred(a)))
            })
        })
    }
}
