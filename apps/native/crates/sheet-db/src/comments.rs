//! Review threads are stored separately from the authored document and its undo history.

use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sheet_model::merge::{Merged, Scope, Side};
use sheet_model::{Document, Node, NodeId, new_id, pages::PageId};

use crate::{Db, DbError, LOCAL_USER, branches::Status as BranchStatus, now_ms, sql};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS comment_thread (
    id TEXT NOT NULL,
    design_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    anchor TEXT NOT NULL,
    label TEXT NOT NULL,
    status TEXT NOT NULL,
    markup TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    allow_direct INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (id, user_id),
    FOREIGN KEY (design_id, user_id) REFERENCES design(id, user_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS comment_thread_design_idx ON comment_thread(user_id, design_id, created_at);
CREATE TABLE IF NOT EXISTS comment_message (
    id TEXT NOT NULL,
    thread_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    author TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    edited_at INTEGER,
    PRIMARY KEY (id, user_id),
    FOREIGN KEY (thread_id, user_id) REFERENCES comment_thread(id, user_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS comment_message_thread_idx ON comment_message(user_id, thread_id, created_at);
CREATE TABLE IF NOT EXISTS comment_image (
    id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    name TEXT NOT NULL,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    png BLOB NOT NULL,
    thumbnail BLOB NOT NULL,
    PRIMARY KEY (id, user_id),
    FOREIGN KEY (message_id, user_id) REFERENCES comment_message(id, user_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS comment_image_message_idx ON comment_image(user_id, message_id);
CREATE TABLE IF NOT EXISTS comment_reaction (
    message_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    author TEXT NOT NULL,
    PRIMARY KEY (message_id, user_id, author),
    FOREIGN KEY (message_id, user_id) REFERENCES comment_message(id, user_id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS comment_migration (id INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS comment_activity (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    design_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    thread_id TEXT NOT NULL,
    author TEXT NOT NULL,
    event TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (design_id, user_id) REFERENCES design(id, user_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS comment_activity_thread_idx ON comment_activity(user_id, design_id, thread_id, sequence);
CREATE TRIGGER IF NOT EXISTS comment_message_posted AFTER INSERT ON comment_message BEGIN
    INSERT INTO comment_activity(design_id, user_id, thread_id, author, event, created_at)
    SELECT design_id, NEW.user_id, NEW.thread_id, NEW.author,
           json_object('kind', 'posted', 'messageId', NEW.id), NEW.created_at
    FROM comment_thread WHERE id = NEW.thread_id AND user_id = NEW.user_id;
END;
CREATE TRIGGER IF NOT EXISTS comment_message_edited AFTER UPDATE OF body ON comment_message
WHEN OLD.body <> NEW.body BEGIN
    INSERT INTO comment_activity(design_id, user_id, thread_id, author, event, created_at)
    SELECT design_id, NEW.user_id, NEW.thread_id, NEW.author,
           json_object('kind', 'edited', 'messageId', NEW.id, 'previous', OLD.body, 'current', NEW.body), NEW.edited_at
    FROM comment_thread WHERE id = NEW.thread_id AND user_id = NEW.user_id;
END;
CREATE TRIGGER IF NOT EXISTS comment_status_changed AFTER UPDATE OF status ON comment_thread
WHEN json_valid(OLD.status) AND json_valid(NEW.status)
 AND json_remove(OLD.status, '$.session', '$.since', '$.expires') <> json_remove(NEW.status, '$.session', '$.since', '$.expires') BEGIN
    INSERT INTO comment_activity(design_id, user_id, thread_id, author, event, created_at)
    VALUES (NEW.design_id, NEW.user_id, NEW.id, CASE json_extract(NEW.status, '$.kind')
                WHEN 'working' THEN coalesce(json_extract(NEW.status, '$.agent'), 'Agent')
                WHEN 'proposed' THEN coalesce(json_extract(NEW.status, '$.agent'), 'Agent')
                ELSE coalesce(json_extract(NEW.status, '$.by'), 'user') END,
            json_object('kind', 'status', 'previous', json_remove(OLD.status, '$.session', '$.since', '$.expires'),
                        'current', json_remove(NEW.status, '$.session', '$.since', '$.expires')), NEW.updated_at);
END;
CREATE TRIGGER IF NOT EXISTS comment_direct_changed AFTER UPDATE OF allow_direct ON comment_thread
WHEN OLD.allow_direct <> NEW.allow_direct BEGIN
    INSERT INTO comment_activity(design_id, user_id, thread_id, author, event, created_at)
    VALUES (NEW.design_id, NEW.user_id, NEW.id, 'user', json_object('kind', 'directFix', 'allowed', json(iif(NEW.allow_direct, 'true', 'false'))), NEW.updated_at);
END;
CREATE TRIGGER IF NOT EXISTS comment_thread_deleted BEFORE DELETE ON comment_thread
WHEN EXISTS(SELECT 1 FROM design WHERE id = OLD.design_id AND user_id = OLD.user_id) BEGIN
    INSERT INTO comment_activity(design_id, user_id, thread_id, author, event, created_at)
    VALUES (OLD.design_id, OLD.user_id, OLD.id, 'user', json_object('kind', 'deleted'), CAST(unixepoch('subsec') * 1000 AS INTEGER));
END;
CREATE TRIGGER IF NOT EXISTS comment_reaction_added AFTER INSERT ON comment_reaction BEGIN
    INSERT INTO comment_activity(design_id, user_id, thread_id, author, event, created_at)
    SELECT t.design_id, NEW.user_id, m.thread_id, NEW.author,
           json_object('kind', 'reaction', 'messageId', NEW.message_id, 'agrees', json('true')), CAST(unixepoch('subsec') * 1000 AS INTEGER)
    FROM comment_message m JOIN comment_thread t ON t.id = m.thread_id AND t.user_id = m.user_id
    WHERE m.id = NEW.message_id AND m.user_id = NEW.user_id;
END;
CREATE TRIGGER IF NOT EXISTS comment_reaction_removed AFTER DELETE ON comment_reaction BEGIN
    INSERT INTO comment_activity(design_id, user_id, thread_id, author, event, created_at)
    SELECT t.design_id, OLD.user_id, m.thread_id, OLD.author,
           json_object('kind', 'reaction', 'messageId', OLD.message_id, 'agrees', json('false')), CAST(unixepoch('subsec') * 1000 AS INTEGER)
    FROM comment_message m JOIN comment_thread t ON t.id = m.thread_id AND t.user_id = m.user_id
    WHERE m.id = OLD.message_id AND m.user_id = OLD.user_id;
END;
-- An older Sheet process may still be connected during the transition release.
CREATE TRIGGER IF NOT EXISTS legacy_comment_inserted AFTER INSERT ON design_comment BEGIN
    INSERT OR IGNORE INTO comment_thread (id, design_id, user_id, anchor, label, status, markup, created_at, updated_at)
    VALUES (NEW.id, NEW.design_id, NEW.user_id, json_object('kind', 'node', 'nodeId', NEW.node_id), NEW.node_label,
        CASE WHEN NEW.resolved_at IS NULL THEN json_object('kind', 'open')
             ELSE json_object('kind', 'resolved', 'by', 'user', 'at', NEW.resolved_at) END,
        '[]', NEW.created_at, NEW.updated_at);
    INSERT OR IGNORE INTO comment_message (id, thread_id, user_id, author, body, created_at)
    VALUES (NEW.id, NEW.id, NEW.user_id, NEW.author, NEW.body, NEW.created_at);
END;
CREATE TRIGGER IF NOT EXISTS legacy_comment_resolved AFTER UPDATE OF resolved_at ON design_comment
WHEN OLD.resolved_at IS NOT NEW.resolved_at BEGIN
    UPDATE comment_thread
    SET status = CASE WHEN NEW.resolved_at IS NULL THEN json_object('kind', 'open')
                      ELSE json_object('kind', 'resolved', 'by', 'user', 'at', NEW.resolved_at) END,
        updated_at = NEW.updated_at
    WHERE id = NEW.id AND user_id = NEW.user_id AND design_id = NEW.design_id
        AND CASE WHEN json_valid(status) THEN
            (json_extract(status, '$.kind') = 'open' AND OLD.resolved_at IS NULL)
            OR (json_extract(status, '$.kind') = 'resolved' AND json_extract(status, '$.at') = OLD.resolved_at)
        ELSE false END;
END;
"#;

pub(crate) fn migrate(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(SCHEMA)
        .map_err(sql("create comment tables"))?;
    if conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM comment_migration WHERE id = 2)",
            [],
            |row| row.get::<_, bool>(0),
        )
        .map_err(sql("check comment schema"))?
    {
        return Ok(());
    }
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)
        .map_err(sql("begin comment migration"))?;
    let first = tx
        .execute("INSERT OR IGNORE INTO comment_migration VALUES (1)", [])
        .map_err(sql("check comment migration"))?;
    if first != 0 {
        tx.execute_batch(
            r#"
            INSERT OR IGNORE INTO comment_thread (id, design_id, user_id, anchor, label, status, markup, created_at, updated_at)
            SELECT id, design_id, user_id, json_object('kind', 'node', 'nodeId', node_id),
                node_label, CASE WHEN resolved_at IS NULL THEN json_object('kind', 'open')
                     ELSE json_object('kind', 'resolved', 'by', 'user', 'at', resolved_at) END,
                '[]', created_at, updated_at
            FROM design_comment;
            INSERT OR IGNORE INTO comment_message (id, thread_id, user_id, author, body, created_at)
            SELECT id, id, user_id, author, body, created_at FROM design_comment;
        "#,
        )
        .map_err(sql("migrate existing comments"))?;
    }
    let activity = tx
        .execute("INSERT OR IGNORE INTO comment_migration VALUES (2)", [])
        .map_err(sql("check comment activity migration"))?;
    if activity != 0 {
        tx.execute_batch(r#"
            INSERT INTO comment_activity(design_id, user_id, thread_id, author, event, created_at)
            SELECT t.design_id, m.user_id, m.thread_id, m.author,
                   json_object('kind', 'posted', 'messageId', m.id), m.created_at
            FROM comment_message m JOIN comment_thread t ON t.id = m.thread_id AND t.user_id = m.user_id
            WHERE NOT EXISTS (SELECT 1 FROM comment_activity a WHERE a.user_id = m.user_id AND a.design_id = t.design_id AND a.thread_id = m.thread_id
                         AND json_extract(a.event, '$.kind') = 'posted' AND json_extract(a.event, '$.messageId') = m.id)
            ORDER BY m.created_at, m.rowid;
        "#).map_err(sql("preserve comment activity"))?;
    }
    tx.commit().map_err(sql("commit comment migration"))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Anchor {
    Node {
        node_id: NodeId,
        #[serde(default)]
        at: Option<[f32; 2]>,
        #[serde(default)]
        fallback: Option<Position>,
    },
    Region {
        page_id: PageId,
        rect: [f32; 4],
        #[serde(default)]
        node_ids: Vec<NodeId>,
    },
    Text {
        node_id: NodeId,
        start: usize,
        end: usize,
        #[serde(default)]
        fallback: Option<Position>,
    },
    Canvas {
        page_id: PageId,
        at: [f32; 2],
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub page_id: PageId,
    pub at: [f32; 2],
}

fn finite(values: &[f32]) -> bool {
    values
        .iter()
        .all(|v| v.is_finite() && v.abs() <= 1_000_000.0)
}

impl Anchor {
    pub fn node_ids(&self) -> &[NodeId] {
        match self {
            Self::Node { node_id, .. } | Self::Text { node_id, .. } => {
                std::slice::from_ref(node_id)
            }
            Self::Region { node_ids, .. } => node_ids,
            Self::Canvas { .. } => &[],
        }
    }

    pub fn position(&self) -> Option<Position> {
        match self {
            Self::Node { fallback, .. } | Self::Text { fallback, .. } => fallback.clone(),
            Self::Region { page_id, rect, .. } => Some(Position {
                page_id: page_id.clone(),
                at: [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0],
            }),
            Self::Canvas { page_id, at } => Some(Position {
                page_id: page_id.clone(),
                at: *at,
            }),
        }
    }

    pub fn validate(&self, doc: &Document) -> Result<(), DbError> {
        let placement_ok = match self {
            Self::Node { at, .. } => at.is_none_or(|a| a.iter().all(|x| (0.0..=1.0).contains(x))),
            Self::Text {
                node_id,
                start,
                end,
                ..
            } => match doc.nodes.get(node_id) {
                Some(Node::Text(t)) => {
                    start < end
                        && *end <= t.text.len()
                        && t.text.is_char_boundary(*start)
                        && t.text.is_char_boundary(*end)
                }
                _ => false,
            },
            Self::Region { rect, .. } => finite(rect) && rect[2] > 0.0 && rect[3] > 0.0,
            Self::Canvas { at, .. } => finite(at),
        };
        let page_ok = self
            .position()
            .is_none_or(|p| finite(&p.at) && p.page_id.is_none_or(|id| doc.is_page_node(&id)));
        if !placement_ok
            || !page_ok
            || self.node_ids().len() > 100
            || self.node_ids().iter().any(|id| !doc.nodes.contains_key(id))
        {
            return Err(DbError::Invalid(
                "Choose a valid comment anchor on this design.".into(),
            ));
        }
        Ok(())
    }
}

pub use sheet_model::annotations::Markup;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Status {
    Open,
    Assigned {
        agent: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        batch_id: Option<String>,
    },
    Working {
        agent: String,
        session: String,
        since: i64,
        expires: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        assigned_to: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        batch_id: Option<String>,
    },
    Proposed {
        branch_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    Resolved {
        by: String,
        at: i64,
        #[serde(default)]
        transaction_ids: Vec<String>,
        #[serde(default)]
        version_id: Option<String>,
    },
    Dismissed {
        by: String,
        at: i64,
    },
}

impl Status {
    pub fn agent(&self) -> Option<&str> {
        match self {
            Self::Assigned { agent, .. } | Self::Working { agent, .. } => Some(agent),
            Self::Proposed { agent, .. } => agent.as_deref(),
            _ => None,
        }
    }

    pub fn batch_id(&self) -> Option<&str> {
        match self {
            Self::Assigned { batch_id, .. } | Self::Working { batch_id, .. } => batch_id.as_deref(),
            _ => None,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Assigned { .. } => "assigned",
            Self::Working { .. } => "working",
            Self::Proposed { .. } => "proposed",
            Self::Resolved { .. } => "resolved",
            Self::Dismissed { .. } => "dismissed",
        }
    }

    pub fn claimable(&self, kind: &str, session: &str, now: i64) -> bool {
        match self {
            Self::Open => true,
            Self::Assigned { agent, .. } => agent == "any" || agent.eq_ignore_ascii_case(kind),
            Self::Working {
                session: owner,
                expires,
                assigned_to,
                ..
            } => {
                owner == session
                    || (*expires <= now
                        && assigned_to.as_deref().is_none_or(|target| {
                            target == "any" || target.eq_ignore_ascii_case(kind)
                        }))
            }
            _ => false,
        }
    }

    fn closed_at(&self) -> Option<i64> {
        match self {
            Self::Resolved { at, .. } | Self::Dismissed { at, .. } => Some(*at),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub author: String,
    pub body: String,
    pub created_at: i64,
    pub edited_at: Option<i64>,
    pub agreements: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
}

/// Only metadata is listed with a thread. Picture data is private to that thread,
/// separate from design assets, handoff links and authored document history.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
}

pub struct NewImage {
    pub name: String,
    pub png: Vec<u8>,
    pub thumbnail: Vec<u8>,
}

pub const MAX_IMAGES: usize = 4;
pub const IMAGE_EDGE: u32 = 1600;

pub enum ImageSize {
    Full,
    Thumbnail,
}

fn dimensions(png: &[u8], max: u32) -> Result<(u32, u32), DbError> {
    if let Some(header) = png.get(..24)
        && header.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        && png.len() <= 12 * 1024 * 1024
    {
        let width = u32::from_be_bytes([header[16], header[17], header[18], header[19]]);
        let height = u32::from_be_bytes([header[20], header[21], header[22], header[23]]);
        if width.min(height) > 0 && width.max(height) <= max {
            return Ok((width, height));
        }
    }
    Err(DbError::Invalid("The attached picture is invalid or too large. Replace it and try again.".into()))
}

/// The root message fields also appear on the thread for older clients.
#[derive(Clone, Debug, PartialEq)]
pub struct Comment {
    pub id: String,
    pub node_id: String,
    pub node_label: String,
    pub body: String,
    pub author: String,
    pub resolved_at: Option<i64>,
    pub created_at: i64,
    pub anchor: Anchor,
    pub status: Status,
    pub messages: Vec<Message>,
    pub markup: Vec<Markup>,
    pub allow_direct: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub sequence: i64,
    pub author: String,
    pub event: serde_json::Value,
    pub created_at: i64,
}

/// Keep the existing author keys and reaction primary key. New MCP authors
/// include a session-specific digest so a recycled display name cannot inherit
/// ownership. Never store a bearer token in a message or activity event.
pub fn agent_author(name: &str, session: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("mcp:{:x}:{name}", Sha256::digest(session.as_bytes()))
}

/// Legacy messages and the local user have always stored plain display names.
fn display_author(key: String) -> String {
    match key.strip_prefix("mcp:").and_then(|s| s.split_once(':')) {
        Some((digest, name)) if digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()) => {
            name.to_owned()
        }
        _ => key,
    }
}

pub fn mention(body: &str) -> Option<&'static str> {
    body.split(|c: char| !c.is_ascii_alphanumeric() && c != '@' && c != '-')
        .find_map(|word| {
            ["claude", "codex", "cursor", "pi", "any"]
                .into_iter()
                .find(|agent| {
                    word.strip_prefix('@')
                        .is_some_and(|word| word.eq_ignore_ascii_case(agent))
                })
        })
}

/// Which of a draft's edits an apply put on Main, to tell the comments it answered from those
/// whose fix was turned down.
pub(crate) struct Landing<'a> {
    base: &'a Document,
    draft: &'a Document,
    merged: &'a Document,
    /// Layers with a conflict that kept Main.
    kept_main: HashSet<&'a str>,
    /// Layers that copy a component. A conflict over one is filed under the template or the
    /// instance record, so what they hold is compared instead. Empty when no conflict kept Main.
    bound: HashSet<NodeId>,
    lost_css: bool,
    lost_any: bool,
}

impl<'a> Landing<'a> {
    pub(crate) fn new(
        base: &'a Document,
        draft: &'a Document,
        merged: &'a Merged,
        picks: &BTreeMap<String, Side>,
    ) -> Self {
        let lost: Vec<_> = merged
            .conflicts
            .iter()
            .filter(|c| picks.get(&c.id) != Some(&Side::Branch))
            .collect();
        let kept_main: HashSet<&str> = lost
            .iter()
            .filter(|c| c.scope == Scope::Node)
            .map(|c| c.target_id.as_str())
            .collect();
        let lost_components: HashSet<&str> = lost
            .iter()
            .filter(|c| c.scope == Scope::Component)
            .map(|c| c.target_id.as_str())
            .collect();
        let lost_instances: HashSet<&str> = lost
            .iter()
            .filter(|c| c.scope == Scope::Instance)
            .map(|c| c.target_id.as_str())
            .collect();
        let mut bound = HashSet::new();
        for doc in [base, draft] {
            for (live, binding) in doc.bound_index() {
                let comp_lost = doc
                    .instances
                    .get(&binding.instance)
                    .is_some_and(|inst| lost_components.contains(inst.component_id.as_str()));
                if kept_main.contains(binding.template.as_str())
                    || lost_instances.contains(binding.instance.as_str())
                    || comp_lost
                {
                    bound.insert(live);
                }
            }
        }
        let dropped_stylesheet = draft.stylesheets.iter().any(|(id, after)| {
            !merged.document.stylesheets.contains_key(id)
                && base.stylesheets.get(id).is_none_or(|before| {
                    before.name != after.name
                        || before.order != after.order
                        || before.rules != after.rules
                })
        });
        let lost_css = dropped_stylesheet
            || lost
                .iter()
                .any(|c| matches!(c.scope, Scope::Stylesheet | Scope::Rule));
        let mut landing = Self {
            base,
            draft,
            merged: &merged.document,
            kept_main,
            bound,
            lost_css,
            lost_any: dropped_stylesheet || lost.iter().any(|c| c.scope != Scope::Node),
        };
        landing.lost_any |= base
            .nodes
            .keys()
            .chain(draft.nodes.keys())
            .any(|id| landing.edited(id) && landing.lost(id));
        landing
    }

    fn edited(&self, id: &str) -> bool {
        self.base.nodes.get(id) != self.draft.nodes.get(id)
            || self.base.layer_state(id) != self.draft.layer_state(id)
    }

    /// Whether Main went without the draft's edit to layer `id`.
    fn lost(&self, id: &str) -> bool {
        match (self.draft.nodes.get(id), self.merged.nodes.get(id)) {
            (None, None) => false,
            (Some(draft), Some(merged)) => {
                draft != merged && (self.kept_main.contains(id) || self.bound.contains(id))
            }
            _ => true,
        }
    }

    /// Whether the fix for a comment at `anchor` is on Main. The draft's edits to the layers it
    /// points at decide. When there are none the fix is somewhere else in the draft, and only a
    /// draft that landed whole is sure to include it. A lost CSS edit or lost ancestor edit could
    /// have carried inherited styling for this layer. When in doubt the comment stays open:
    /// closing it again takes a click, and nobody reads a resolved one again.
    fn answers(&self, anchor: &Anchor) -> bool {
        if !self.lost_any {
            return self.base.differs(self.draft);
        }
        let mut edits = HashSet::new();
        let mut ancestors = HashSet::new();
        for doc in [self.base, self.draft] {
            for id in anchor.node_ids().iter().filter(|id| doc.nodes.contains_key(id)) {
                edits.insert(id.clone());
                edits.extend(doc.descendants(&doc.index(), id));
            }
        }
        for doc in [self.base, self.draft, self.merged] {
            let mut seen = HashSet::new();
            for id in anchor.node_ids().iter().filter(|id| doc.nodes.contains_key(id)) {
                let mut cur = doc.nodes.get(id).and_then(sheet_model::Node::parent_id);
                while let Some(parent) = cur {
                    if !seen.insert(parent) {
                        break;
                    }
                    ancestors.insert(parent.to_owned());
                    cur = doc.nodes.get(parent).and_then(sheet_model::Node::parent_id);
                }
            }
        }
        edits.retain(|id| self.edited(id));
        !self.lost_css
            && !edits.is_empty()
            && !edits.iter().any(|id| self.lost(id))
            && !ancestors.iter().any(|id| self.edited(id) && self.lost(id))
    }
}

pub struct NewComment<'a> {
    pub anchor: Anchor,
    pub label: &'a str,
    pub body: &'a str,
    pub author: &'a str,
    pub markup: Vec<Markup>,
    pub assign: Option<&'a str>,
}

type ThreadRow = (String, String, String, String, String, i64, bool);

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ThreadRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
    ))
}

fn encode<T: Serialize>(value: &T) -> Result<String, DbError> {
    serde_json::to_string(value)
        .map_err(|e| DbError::Invalid(format!("Could not store the comment ({e}).")))
}

fn decode<T: DeserializeOwned>(value: &str, id: &str) -> Result<T, DbError> {
    serde_json::from_str(value)
        .map_err(|e| DbError::Invalid(format!("Comment {id} could not be read ({e}).")))
}

fn body(text: &str) -> Result<&str, DbError> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 2_000 {
        return Err(DbError::Invalid(
            "A comment needs 1 to 2000 characters. Nothing was saved.".into(),
        ));
    }
    Ok(text)
}

fn message_body<'a>(text: &'a str, images: &[NewImage]) -> Result<&'a str, DbError> {
    if images.len() > MAX_IMAGES {
        return Err(DbError::Invalid(format!("Attach up to {MAX_IMAGES} pictures per message. Nothing was saved.")));
    }
    if !images.is_empty() && text.trim().is_empty() { Ok("") } else { body(text) }
}

fn assigned(agent: &str) -> Result<Status, DbError> {
    let agent = agent.trim().to_ascii_lowercase();
    if agent.is_empty() || agent.len() > 80 || agent.chars().any(char::is_control) {
        return Err(DbError::Invalid(
            "Choose a valid agent for this comment.".into(),
        ));
    }
    Ok(Status::Assigned {
        agent,
        batch_id: None,
    })
}

impl Db {
    /// The assigned or working members of a job. A proposal links them to one branch.
    pub fn comment_batch(&self, design: &str, batch: &str) -> Result<Vec<String>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM comment_thread WHERE design_id = ?1 AND user_id = ?2
             AND CASE WHEN json_valid(status) THEN json_extract(status, '$.batchId') END = ?3 ORDER BY created_at, rowid"
        ).map_err(sql("list review batch"))?;
        stmt.query_map(params![design, LOCAL_USER, batch], |r| r.get(0))
            .map_err(sql("list review batch"))?
            .collect::<Result<_, _>>()
            .map_err(sql("read review batch"))
    }

    fn require_comment_batches(
        &self,
        design: &str,
        ids: &[&str],
        threads: &[Comment],
    ) -> Result<(), DbError> {
        let batches: std::collections::BTreeSet<_> =
            threads.iter().filter_map(|c| c.status.batch_id()).collect();
        for batch in batches {
            let members = self.comment_batch(design, batch)?;
            if members.iter().any(|id| !ids.contains(&id.as_str())) {
                return Err(DbError::Invalid(format!(
                    "Pass every comment in this review batch as commentIds: {}.",
                    members.join(", ")
                )));
            }
        }
        Ok(())
    }

    /// Newest first, including the final event for a thread that was deleted.
    pub fn comment_activity(&self, design: &str, id: &str) -> Result<Vec<Activity>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT sequence, author, event, created_at FROM comment_activity
             WHERE design_id = ?1 AND user_id = ?2 AND thread_id = ?3 ORDER BY sequence DESC LIMIT 100"
        ).map_err(sql("list comment activity"))?;
        let rows = stmt
            .query_map(params![design, LOCAL_USER, id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?, r.get(3)?))
            })
            .map_err(sql("list comment activity"))?;
        rows.map(|r| {
            let (sequence, author, event, created_at) = r.map_err(sql("read comment activity"))?;
            Ok(Activity {
                sequence,
                author: display_author(author),
                event: decode(&event, id)?,
                created_at,
            })
        })
        .collect()
    }

    /// Save the observed position of a live anchor. A stale editor cannot replace an
    /// anchor another connection already refreshed.
    pub fn remember_comment_position(
        &self,
        design: &str,
        id: &str,
        old: &Anchor,
        position: Position,
    ) -> Result<Option<Anchor>, DbError> {
        let mut next = old.clone();
        match &mut next {
            Anchor::Node { fallback, .. } | Anchor::Text { fallback, .. }
                if fallback.as_ref() != Some(&position) =>
            {
                *fallback = Some(position)
            }
            _ => return Ok(None),
        }
        if !finite(&next.position().map_or([0.0; 2], |p| p.at)) {
            return Ok(None);
        }
        let updated = self.conn.execute(
            "UPDATE comment_thread SET anchor = ?1 WHERE design_id = ?2 AND user_id = ?3 AND id = ?4 AND json_extract(anchor, '$.fallback') IS json_extract(?5, '$.fallback')",
            params![encode(&next)?, design, LOCAL_USER, id, encode(old)?],
        ).map_err(sql("save comment position"))?;
        Ok((updated == 1).then_some(next))
    }

    pub fn create_comment(
        &self,
        design: &str,
        node_id: &str,
        node_label: &str,
        body: &str,
    ) -> Result<Comment, DbError> {
        self.create_comment_thread(
            design,
            NewComment {
                anchor: Anchor::Node {
                    node_id: node_id.into(),
                    at: None,
                    fallback: None,
                },
                label: node_label,
                body,
                author: "user",
                markup: Vec::new(),
                assign: mention(body),
            },
        )
    }

    pub fn create_comment_thread(
        &self,
        design: &str,
        new: NewComment<'_>,
    ) -> Result<Comment, DbError> {
        self.create_comment_with_images(design, new, &[])
    }

    pub fn create_comment_with_images(
        &self, design: &str, new: NewComment<'_>, images: &[NewImage],
    ) -> Result<Comment, DbError> {
        let text = message_body(new.body, images)?;
        if new.markup.len() > 64 || new.markup.iter().any(|mark| !mark.valid()) {
            return Err(DbError::Invalid(
                "A comment can contain up to 64 valid markup shapes.".into(),
            ));
        }
        let status = new
            .assign
            .map(assigned)
            .transpose()?
            .unwrap_or(Status::Open);
        let id = new_id("comment");
        let now = now_ms();
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
            .map_err(sql("begin comment"))?;
        tx.execute(
            "INSERT INTO comment_thread (id, design_id, user_id, anchor, label, status, markup, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            params![
                id,
                design,
                LOCAL_USER,
                encode(&new.anchor)?,
                new.label,
                encode(&status)?,
                encode(&new.markup)?,
                now
            ],
        )
        .map_err(sql("save comment thread"))?;
        self.insert_message(&id, new.author, text, now, images)?;
        let thread = self.comment(design, &id)?;
        tx.commit().map_err(sql("commit comment"))?;
        Ok(thread)
    }

    pub fn delete_comment(&self, design: &str, id: &str) -> Result<(), DbError> {
        self.conn
            .execute(
                "DELETE FROM comment_thread WHERE id = ?1 AND design_id = ?2 AND user_id = ?3",
                params![id, design, LOCAL_USER],
            )
            .map_err(sql("delete comment"))?;
        Ok(())
    }

    pub fn comment_image(
        &self, design: &str, thread: &str, image: &str, size: ImageSize,
    ) -> Result<Vec<u8>, DbError> {
        let thumb = matches!(size, ImageSize::Thumbnail);
        self.conn.query_row(
            "SELECT CASE WHEN ?5 THEN i.thumbnail ELSE i.png END
             FROM comment_image i JOIN comment_message m ON m.id=i.message_id AND m.user_id=i.user_id
             JOIN comment_thread t ON t.id=m.thread_id AND t.user_id=m.user_id
             WHERE i.user_id=?1 AND t.design_id=?2 AND t.id=?3 AND i.id=?4",
            params![LOCAL_USER, design, thread, image, thumb], |r| r.get(0),
        ).optional().map_err(sql("read comment picture"))?
            .ok_or_else(|| DbError::Invalid("This picture is no longer in the thread. Refresh the comments.".into()))
    }

    pub fn comments(&self, design: &str) -> Result<Vec<Comment>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, anchor, label, status, markup, created_at, allow_direct FROM comment_thread WHERE design_id = ?1 AND user_id = ?2 ORDER BY created_at, rowid"
        ).map_err(sql("list comments"))?;
        let rows = stmt
            .query_map(params![design, LOCAL_USER], row)
            .map_err(sql("list comments"))?;
        Ok(rows
            .filter_map(|r| {
                match r
                    .map_err(sql("read comment"))
                    .and_then(|r| self.read_thread(r))
                {
                    Ok(thread) => Some(thread),
                    Err(error) => {
                        eprintln!("[sheet] {error}");
                        None
                    }
                }
            })
            .collect())
    }

    pub fn comment(&self, design: &str, id: &str) -> Result<Comment, DbError> {
        let thread = self.conn.query_row(
            "SELECT id, anchor, label, status, markup, created_at, allow_direct FROM comment_thread WHERE design_id = ?1 AND user_id = ?2 AND id = ?3",
            params![design, LOCAL_USER, id], row,
        ).optional().map_err(sql("read comment thread"))?;
        match thread {
            Some(thread) => self.read_thread(thread),
            None => Err(DbError::Invalid(format!(
                "Comment {id} is no longer in this design."
            ))),
        }
    }

    fn read_thread(
        &self,
        (id, anchor, node_label, status, markup, created_at, allow_direct): ThreadRow,
    ) -> Result<Comment, DbError> {
        let anchor: Anchor = decode(&anchor, &id)?;
        let status: Status = decode(&status, &id)?;
        let markup = decode(&markup, &id)?;
        let mut stmt = self.conn.prepare(
            "SELECT m.id, m.author, m.body, m.created_at, m.edited_at,
                (SELECT json_group_array(r.author) FROM comment_reaction r WHERE r.message_id = m.id AND r.user_id = m.user_id)
            FROM comment_message m WHERE m.thread_id = ?1 AND m.user_id = ?2 ORDER BY m.created_at, m.rowid",
        ).map_err(sql("list replies"))?;
        let mut images = self.conn.prepare_cached(
            "SELECT id, name, width, height FROM comment_image WHERE user_id=?1 AND message_id=?2 ORDER BY rowid"
        ).map_err(sql("list comment pictures"))?;
        let messages = stmt
            .query_map(params![id, LOCAL_USER], |r| {
                let message_id: String = r.get(0)?;
                let attachments = images.query_map(params![LOCAL_USER, message_id], |pic| Ok(Attachment {
                    id: pic.get(0)?, name: pic.get(1)?, width: pic.get(2)?, height: pic.get(3)?,
                }))?.collect::<Result<Vec<_>, _>>()?;
                Ok(Message {
                    id: message_id,
                    attachments,
                    author: display_author(r.get(1)?),
                    body: r.get(2)?,
                    created_at: r.get(3)?,
                    edited_at: r.get(4)?,
                    agreements: serde_json::from_str::<Vec<String>>(&r.get::<_, String>(5)?)
                        .unwrap_or_default()
                        .into_iter()
                        .map(display_author)
                        .collect(),
                })
            })
            .map_err(sql("list replies"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql("read replies"))?;
        let first = messages
            .first()
            .ok_or_else(|| DbError::Invalid(format!("Comment {id} has no opening message.")))?;
        let node_id = anchor.node_ids().first().cloned().unwrap_or_default();
        Ok(Comment {
            id,
            node_id,
            node_label,
            body: first.body.clone(),
            author: first.author.clone(),
            resolved_at: status.closed_at(),
            created_at,
            anchor,
            status,
            messages,
            markup,
            allow_direct,
        })
    }

    pub fn set_comment_direct_fix(
        &self,
        design: &str,
        id: &str,
        allow: bool,
    ) -> Result<(), DbError> {
        let written = self.conn.execute(
            "UPDATE comment_thread SET allow_direct = ?1, updated_at = ?2 WHERE design_id = ?3 AND user_id = ?4 AND id = ?5",
            params![allow, now_ms(), design, LOCAL_USER, id],
        ).map_err(sql("save direct fix preference"))?;
        if written == 0 {
            return Err(DbError::Invalid(format!(
                "Comment {id} is no longer in this design."
            )));
        }
        Ok(())
    }

    fn insert_message(
        &self,
        id: &str,
        author: &str,
        text: &str,
        at: i64,
        images: &[NewImage],
    ) -> Result<Message, DbError> {
        let mut message = Message {
            id: new_id("reply"),
            author: display_author(author.into()),
            body: text.into(),
            created_at: at,
            edited_at: None,
            agreements: Vec::new(),
            attachments: Vec::new(),
        };
        self.conn
            .execute(
                "INSERT INTO comment_message (id, thread_id, user_id, author, body, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![message.id, id, LOCAL_USER, author, text, at],
            )
            .map_err(sql("save reply"))?;
        for image in images {
            let (width, height) = dimensions(&image.png, IMAGE_EDGE)?;
            dimensions(&image.thumbnail, 256)?;
            let id = new_id("picture");
            self.conn.execute(
                "INSERT INTO comment_image (id, message_id, user_id, name, width, height, png, thumbnail)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![id, message.id, LOCAL_USER, image.name, width, height, image.png, image.thumbnail],
            ).map_err(sql("save comment picture"))?;
            message.attachments.push(Attachment { id, name: image.name.clone(), width, height });
        }
        Ok(message)
    }

    pub fn edit_comment_message(
        &self,
        design: &str,
        thread: &str,
        message: &str,
        author: &str,
        text: &str,
    ) -> Result<(), DbError> {
        let text = body(text)?;
        let changed = self
            .conn
            .execute(
                "UPDATE comment_message SET body = ?1, edited_at = ?2
            WHERE id = ?3 AND thread_id = ?4 AND user_id = ?5 AND author = ?6 AND EXISTS (
                SELECT 1 FROM comment_thread WHERE id = ?4 AND user_id = ?5 AND design_id = ?7
            )",
                params![text, now_ms(), message, thread, LOCAL_USER, author, design],
            )
            .map_err(sql("edit comment message"))?;
        if changed == 0 {
            return Err(DbError::Invalid(
                "You can edit your own messages in this thread.".into(),
            ));
        }
        Ok(())
    }

    pub fn set_comment_agreement(
        &self,
        design: &str,
        thread: &str,
        message: &str,
        author: &str,
        agree: bool,
    ) -> Result<(), DbError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
            .map_err(sql("begin comment reaction"))?;
        if !self
            .comment(design, thread)?
            .messages
            .iter()
            .any(|m| m.id == message)
        {
            return Err(DbError::Invalid(
                "This message is no longer in the thread.".into(),
            ));
        }
        if agree {
            self.conn
                .execute(
                    "INSERT OR IGNORE INTO comment_reaction VALUES (?1, ?2, ?3)",
                    params![message, LOCAL_USER, author],
                )
                .map_err(sql("save comment reaction"))?;
        } else {
            self.conn.execute("DELETE FROM comment_reaction WHERE message_id = ?1 AND user_id = ?2 AND author = ?3", params![message, LOCAL_USER, author])
                .map_err(sql("remove comment reaction"))?;
        }
        tx.commit().map_err(sql("commit comment reaction"))
    }

    pub fn reply_to_comment(
        &self,
        design: &str,
        id: &str,
        author: &str,
        text: &str,
    ) -> Result<Message, DbError> {
        self.reply_with_images(design, id, author, text, &[])
    }

    pub fn reply_with_images(
        &self, design: &str, id: &str, author: &str, text: &str, images: &[NewImage],
    ) -> Result<Message, DbError> {
        let text = message_body(text, images)?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
            .map_err(sql("begin reply"))?;
        let thread = self.comment(design, id)?;
        let now = now_ms();
        let message = self.insert_message(id, author, text, now, images)?;
        if author == "user"
            && matches!(thread.status, Status::Open | Status::Assigned { .. })
            && let Some(agent) = mention(text)
            && !matches!(&thread.status, Status::Assigned { agent: assigned, .. } if assigned == agent)
        {
            self.write_comment_status(design, id, &assigned(agent)?)?;
        } else {
            self.conn
                .execute(
                    "UPDATE comment_thread SET updated_at = ?1 WHERE id = ?2 AND user_id = ?3",
                    params![now, id, LOCAL_USER],
                )
                .map_err(sql("update comment thread"))?;
        }
        tx.commit().map_err(sql("commit reply"))?;
        Ok(message)
    }

    fn write_comment_status(&self, design: &str, id: &str, status: &Status) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE comment_thread SET status = ?1, updated_at = ?2 WHERE design_id = ?3 AND user_id = ?4 AND id = ?5",
            params![encode(status)?, now_ms(), design, LOCAL_USER, id],
        ).map_err(sql("update comment status"))?;
        Ok(())
    }

    fn change_comment(
        &self,
        design: &str,
        id: &str,
        next: impl FnOnce(Status) -> Result<Status, DbError>,
    ) -> Result<Status, DbError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
            .map_err(sql("begin comment update"))?;
        let status = next(self.comment(design, id)?.status)?;
        self.write_comment_status(design, id, &status)?;
        tx.commit().map_err(sql("commit comment update"))?;
        Ok(status)
    }

    pub fn assign_comments(&self, design: &str, ids: &[&str], agent: &str) -> Result<(), DbError> {
        if !(1..=100).contains(&ids.len()) {
            return Err(DbError::Invalid(
                "Assign between 1 and 100 comments at a time.".into(),
            ));
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
            .map_err(sql("begin comment assignment"))?;
        let mut target = assigned(agent)?;
        if let Status::Assigned { batch_id, .. } = &mut target {
            *batch_id = (ids.len() > 1).then(|| new_id("review"));
        }
        for id in ids {
            match self.comment(design, id)?.status {
                Status::Open | Status::Assigned { .. } => {
                    self.write_comment_status(design, id, &target)?
                }
                Status::Working { expires, .. } if expires <= now_ms() => {
                    self.write_comment_status(design, id, &target)?
                }
                _ => {
                    return Err(DbError::Invalid(format!(
                        "Comment {id} already has a review in progress or is closed."
                    )));
                }
            }
        }
        tx.commit().map_err(sql("commit comment assignment"))
    }

    pub fn claim_comment(
        &self,
        design: &str,
        id: &str,
        kind: &str,
        session: &str,
        agent: &str,
        lease_ms: i64,
    ) -> Result<Status, DbError> {
        let mut claimed = self.claim_comments(design, &[id], kind, session, agent, lease_ms)?;
        claimed
            .pop()
            .ok_or_else(|| DbError::Invalid("Choose a comment to claim.".into()))
    }

    pub fn claim_comments(
        &self,
        design: &str,
        ids: &[&str],
        kind: &str,
        session: &str,
        agent: &str,
        lease_ms: i64,
    ) -> Result<Vec<Status>, DbError> {
        if !(1..=100).contains(&ids.len()) {
            return Err(DbError::Invalid(
                "Claim between 1 and 100 comments at a time.".into(),
            ));
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
            .map_err(sql("begin comment claim"))?;
        let threads = ids
            .iter()
            .map(|id| self.comment(design, id))
            .collect::<Result<Vec<_>, _>>()?;
        self.require_comment_batches(design, ids, &threads)?;
        let now = now_ms();
        let mut claimed = Vec::with_capacity(ids.len());
        for Comment {
            id, status: prior, ..
        } in threads
        {
            if !prior.claimable(kind, session, now) {
                return Err(DbError::Invalid(format!(
                    "Comment {id} is assigned to someone else or is closed."
                )));
            }
            let (since, batch_id, assigned_to) = match prior {
                Status::Working {
                    session: owner,
                    since,
                    batch_id,
                    assigned_to,
                    ..
                } if owner == session => (since, batch_id, assigned_to),
                Status::Working {
                    batch_id,
                    assigned_to,
                    ..
                } => (now, batch_id, assigned_to),
                Status::Assigned { batch_id, agent } => (now, batch_id, Some(agent)),
                _ => (now, None, None),
            };
            let status = Status::Working {
                agent: agent.into(),
                session: session.into(),
                since,
                expires: now + lease_ms,
                assigned_to,
                batch_id,
            };
            self.write_comment_status(design, &id, &status)?;
            claimed.push(status);
        }
        tx.commit().map_err(sql("commit comment claims"))?;
        Ok(claimed)
    }

    pub fn propose_comment_fix(
        &self,
        design: &str,
        ids: &[&str],
        branch: &str,
        session: &str,
    ) -> Result<(), DbError> {
        if !(1..=100).contains(&ids.len()) {
            return Err(DbError::Invalid(
                "Propose a fix for between 1 and 100 comments.".into(),
            ));
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
            .map_err(sql("begin comment proposal"))?;
        let threads = ids
            .iter()
            .map(|id| self.comment(design, id))
            .collect::<Result<Vec<_>, _>>()?;
        self.require_comment_batches(design, ids, &threads)?;
        let (draft, _, _) = self.draft(design, branch)?;
        if !matches!(draft.status, BranchStatus::Active | BranchStatus::Proposed) {
            return Err(DbError::Invalid(
                "Choose a branch that is still open.".into(),
            ));
        }
        for Comment { id, status, .. } in threads {
            let agent = match status {
                Status::Working {
                    session: owner,
                    expires,
                    agent,
                    ..
                } if owner == session && expires > now_ms() => agent,
                Status::Proposed { branch_id, .. } if branch_id == branch => continue,
                _ => {
                    return Err(DbError::Invalid(format!(
                        "Claim comment {id} before proposing a fix."
                    )));
                }
            };
            self.write_comment_status(
                design,
                &id,
                &Status::Proposed {
                    branch_id: branch.into(),
                    agent: Some(agent),
                },
            )?;
        }
        if draft.status == BranchStatus::Active {
            self.set_draft_status(
                design,
                branch,
                &[BranchStatus::Active],
                BranchStatus::Proposed,
                None,
            )?;
        }
        tx.commit().map_err(sql("commit comment proposal"))
    }

    pub fn set_comment_resolved(
        &self,
        design: &str,
        id: &str,
        resolved: bool,
    ) -> Result<(), DbError> {
        self.resolve_comment_thread(design, id, resolved, "user", None, &[])
            .map(|_| ())
    }

    pub fn dismiss_comment(&self, design: &str, id: &str) -> Result<(), DbError> {
        self.change_comment(design, id, |prior| {
            if matches!(prior, Status::Proposed { .. }) {
                return Err(DbError::Invalid(
                    "Discard the proposed branch before dismissing this comment.".into(),
                ));
            }
            Ok(Status::Dismissed {
                by: "user".into(),
                at: now_ms(),
            })
        })
        .map(|_| ())
    }

    pub fn resolve_comment_thread(
        &self,
        design: &str,
        id: &str,
        resolved: bool,
        by: &str,
        session: Option<&str>,
        transaction_ids: &[String],
    ) -> Result<Status, DbError> {
        self.change_comment(design, id, |prior| {
            if matches!(prior, Status::Proposed { .. }) {
                return Err(DbError::Invalid("Apply or discard the proposed branch first.".into()));
            }
            if session.is_some_and(|session| matches!(&prior, Status::Working { session: owner, expires, .. } if owner != session && *expires > now_ms())) {
                return Err(DbError::Invalid("Another agent is working on this comment.".into()));
            }
            if resolved == prior.closed_at().is_some() {
                return Ok(prior);
            }
            if !resolved {
                return Ok(Status::Open);
            }
            if let Some(session) = session {
                if !matches!(&prior, Status::Working { session: owner, expires, .. } if owner == session && *expires > now_ms()) {
                    return Err(DbError::Invalid("Claim the comment before resolving it.".into()));
                }
                if !self.comment(design, id)?.allow_direct || transaction_ids.is_empty() {
                    return Err(DbError::Invalid("Propose a draft fix. Direct resolution requires the reviewer's permission and the Main transaction IDs.".into()));
                }
            }
            for txn in transaction_ids {
                if !self.conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM canvas_transaction WHERE design_id = ?1 AND user_id = ?2 AND target_key = 'main' AND transaction_id = ?3)",
                    params![design, LOCAL_USER, txn], |r| r.get::<_, bool>(0),
                ).map_err(sql("check comment transaction"))? {
                    return Err(DbError::Invalid(format!("Transaction {txn} is not on Main in this design.")));
                }
            }
            Ok(Status::Resolved { by: by.into(), at: now_ms(), transaction_ids: transaction_ids.to_vec(), version_id: None })
        })
    }

    /// Settles the comments proposed on `branch`. The ones answered by `applied`, a version of Main
    /// and what the branch landed in it, are resolved. The rest reopen, as they all do when the
    /// branch was reopened or closed instead.
    pub(crate) fn finish_branch_comments(
        &self,
        design: &str,
        branch: &str,
        applied: Option<(&str, &Landing<'_>)>,
    ) -> Result<(), DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, anchor FROM comment_thread WHERE design_id = ?1 AND user_id = ?2
             AND CASE WHEN json_valid(status) THEN CASE WHEN json_extract(status, '$.kind') = 'proposed' THEN json_extract(status, '$.branchId') END END = ?3"
        ).map_err(sql("find branch comments"))?;
        let threads = stmt
            .query_map(params![design, LOCAL_USER, branch], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(sql("find branch comments"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql("read branch comments"))?;
        if threads.is_empty() {
            return Ok(());
        }
        let resolved = if let Some((version_id, landing)) = applied {
            let mut stmt = self.conn.prepare(
                "SELECT transaction_id FROM canvas_transaction WHERE design_id = ?1 AND user_id = ?2 AND target_key = ?3 ORDER BY revision"
            ).map_err(sql("read proposed transactions"))?;
            let transaction_ids = stmt
                .query_map(
                    params![design, LOCAL_USER, format!("draft:{branch}")],
                    |r| r.get::<_, String>(0),
                )
                .map_err(sql("read proposed transactions"))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(sql("read proposed transactions"))?;
            let status = Status::Resolved {
                by: "user".into(),
                at: now_ms(),
                transaction_ids,
                version_id: Some(version_id.into()),
            };
            Some((status, landing))
        } else {
            None
        };
        for (id, anchor) in threads {
            let status = match &resolved {
                Some((status, landing)) if landing.answers(&decode(&anchor, &id)?) => status,
                _ => &Status::Open,
            };
            self.write_comment_status(design, &id, status)?;
        }
        Ok(())
    }
}
