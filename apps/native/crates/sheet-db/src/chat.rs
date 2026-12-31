//! A prompt owns a frozen selection, independent of live editor focus. SQLite
//! lets the desktop and a separate stdio or background server see the same scope.
use crate::{Db, DbError, EditorFocus, now_ms, sql};
use rusqlite::{OptionalExtension, params};
use sheet_model::Document;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

fn retiring_by_path() -> &'static Mutex<HashMap<PathBuf, HashSet<String>>> {
    static MAP: OnceLock<Mutex<HashMap<PathBuf, HashSet<String>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn db_key(conn: &rusqlite::Connection) -> Option<PathBuf> {
    let path = conn.path()?;
    if path.is_empty() { return None; }
    Some(PathBuf::from(path))
}

impl Db {
    fn mark_retiring(&self, chat: &str) {
        self.retiring_chats.borrow_mut().insert(chat.to_owned());
        if let Some(key) = db_key(&self.conn)
            && let Ok(mut map) = retiring_by_path().lock()
        {
            map.entry(key).or_default().insert(chat.to_owned());
        }
    }

    fn clear_retiring(&self, chat: &str) {
        self.retiring_chats.borrow_mut().remove(chat);
        if let Some(key) = db_key(&self.conn)
            && let Ok(mut map) = retiring_by_path().lock()
            && let Some(set) = map.get_mut(&key)
        {
            set.remove(chat);
            if set.is_empty() {
                map.remove(&key);
            }
        }
    }

    fn is_retiring(&self, chat: &str) -> bool {
        if self.retiring_chats.borrow().contains(chat) {
            return true;
        }
        db_key(&self.conn).is_some_and(|key| {
            retiring_by_path()
                .lock()
                .ok()
                .and_then(|map| map.get(&key).map(|set| set.contains(chat)))
                .unwrap_or(false)
        })
    }
    /// This runs on the UI thread after a reply. Avoid loading or deserializing
    /// the transactions until an actual undo requests them.
    pub fn chat_owns_range(&self, design: &str, tag: &str, from: i64, to: i64) -> Result<bool, DbError> {
        if to <= from {
            return Ok(false);
        }
        self.conn.query_row(
            "SELECT count(*)=?5-?4 AND count(DISTINCT revision)=?5-?4
                AND count(CASE WHEN substr(author_user_id,instr(author_user_id,'#')+1)=?6 AND instr(author_user_id,'#')>0 THEN 1 END)=?5-?4
             FROM canvas_transaction WHERE user_id=?1 AND design_id=?2 AND target_key=?3
             AND revision>?4 AND revision<=?5 AND base_revision<revision",
            params![crate::LOCAL_USER,design,crate::MAIN,from,to,tag], |row|row.get(0)
        ).map_err(sql("check the author of canvas changes"))
    }

    pub fn begin_chat(&self, chat: &str, focus: &EditorFocus) -> Result<(), DbError> {
        let ids = serde_json::to_string(&focus.selection).map_err(|e| DbError::Invalid(e.to_string()))?;
        self.conn
            .execute("DELETE FROM chat_turn WHERE started < ?1", [now_ms() - 86_400_000])
            .map_err(sql("expire old chat requests"))?;
        let turn = sheet_model::new_id("turn");
        self.conn
            .execute(
                "INSERT OR REPLACE INTO chat_turn(chat,design_id,page,selection,started,turn) VALUES(?,?,?,?,?,?)",
                params![chat, focus.design_id, focus.page_id, ids, now_ms(), turn],
            )
            .map_err(sql("set the chat selection"))?;
        // A new turn in the same session supersedes any deferred deletion.
        self.clear_retiring(chat);
        Ok(())
    }

    pub fn finish_chat(&self, chat: &str) -> Result<(), DbError> {
        let result = self.try_write(|| self.delete_chat(chat));
        if result.is_err() {
            self.mark_retiring(chat);
        } else {
            self.clear_retiring(chat);
        }
        result
    }

    fn delete_chat(&self, chat: &str) -> Result<(), DbError> {
        self.conn.execute("DELETE FROM chat_turn WHERE chat = ?", [chat]).map_err(sql("release the chat selection"))?;
        Ok(())
    }

    /// Keep the original identities across reconnects. A final synchronous
    /// attempt at exit gets the normal SQLite busy timeout.
    pub fn retry_chat_cleanup(&self, quitting: bool) -> bool {
        let mut pending = self.retiring_chats.borrow_mut();
        let key = db_key(&self.conn);
        pending.retain(|tag| {
            let removed = if quitting { self.delete_chat(tag) } else { self.try_write(|| self.delete_chat(tag)) };
            if removed.is_ok()
                && let Some(ref key) = key
                && let Ok(mut map) = retiring_by_path().lock()
                && let Some(set) = map.get_mut(key)
            {
                set.remove(tag);
                if set.is_empty() {
                    map.remove(key);
                }
            }
            removed.is_err()
        });
        !pending.is_empty()
    }

    pub fn chat_turn(&self, chat: &str) -> Result<(String, EditorFocus), DbError> {
        if self.is_retiring(chat) {
            return Err(DbError::Invalid(
                "This chat request is no longer active. Send a new message in Sheet.".into(),
            ));
        }
        let (turn, design_id, page_id, ids): (String, String, Option<String>, String) = self
            .conn
            .query_row(
                "SELECT turn,design_id,page,selection FROM chat_turn WHERE chat=? AND started>=?",
                params![chat, now_ms() - 86_400_000],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(sql("read the chat selection"))?
            .ok_or_else(|| {
                DbError::Invalid("This chat request is no longer active. Send a new message in Sheet.".into())
            })?;
        let selection = serde_json::from_str(&ids).map_err(|e| DbError::Invalid(e.to_string()))?;
        Ok((turn, EditorFocus { design_id, page_id, selection }))
    }

    pub fn chat_focus(&self, chat: &str) -> Result<EditorFocus, DbError> {
        self.chat_turn(chat).map(|(_, focus)| focus)
    }
}

fn inside(doc: &Document, id: &str, roots: &HashSet<&str>) -> bool {
    let mut at = Some(id);
    while let Some(node) = at.and_then(|id| doc.nodes.get(id)) {
        if roots.contains(node.id()) {
            return true;
        }
        at = node.parent_id();
    }
    false
}

pub(super) fn check(before: &Document, after: &Document, selection: &[String]) -> Result<(), DbError> {
    let roots: HashSet<_> = selection.iter().map(String::as_str).collect();
    let outside = || {
        DbError::Invalid("Outside the selected layers. Nothing was saved. Edit only the supplied IDs or their descendants. Use local styles instead of shared rules or component definitions.".into())
    };
    if roots.iter().any(|id| !before.nodes.contains_key(*id)) {
        return Err(DbError::Invalid("A selected layer no longer exists. Ask the user to select it again.".into()));
    }
    if before.stylesheets != after.stylesheets
        || before.stylesheet_order != after.stylesheet_order
        || before.components != after.components
        || before.metadata.page != after.metadata.page
        || before.metadata.stage_colors != after.metadata.stage_colors
        || before.metadata.page_one_name != after.metadata.page_one_name
    {
        return Err(outside());
    }
    // Check both sides. A move cannot import an unrelated subtree, export
    // a child, or move a selected root into an unselected container.
    for (old, new) in [(before, after), (after, before)] {
        for (id, node) in old.nodes.iter() {
            let other = new.nodes.get(id);
            if other == Some(node) && old.layer_state(id) == new.layer_state(id) {
                continue;
            }
            if !inside(old, id, &roots)
                || (roots.contains(id.as_str()) && other.is_some_and(|n| n.parent_id() != node.parent_id()))
            {
                return Err(outside());
            }
        }
        for (id, instance) in old.instances.iter() {
            let other = new.instances.get(id);
            if other == Some(instance) || inside(old, &instance.root_id, &roots) {
                continue;
            }
            let Some(other) = other else {
                return Err(outside());
            };
            let mut old_base = instance.clone();
            let mut new_base = other.clone();
            old_base.overrides.clear();
            new_base.overrides.clear();
            if old_base != new_base {
                return Err(outside());
            }
            for (node_id, ov) in &instance.overrides {
                if other.overrides.get(node_id) != Some(ov) && !inside(old, node_id, &roots) {
                    return Err(outside());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_model::{Node, Operation, Transaction, ops::NodePatch};

    #[test]
    fn closing_a_busy_chat_retries_its_original_identity_without_clearing_a_new_turn() {
        let dir = tempfile::tempdir().expect("library");
        let path = dir.path().join("chat.db");
        let db = Db::open(&path).expect("open");
        let writer = rusqlite::Connection::open(&path).expect("second writer");
        let focus = EditorFocus { design_id: "first".into(), ..Default::default() };
        db.begin_chat("old", &focus).expect("start");
        db.begin_chat("reused", &focus).expect("start");
        writer.execute_batch("BEGIN IMMEDIATE").expect("lock");
        assert!(db.finish_chat("old").expect_err("busy").is_busy());
        assert!(db.finish_chat("reused").expect_err("busy").is_busy());
        assert!(db.retry_chat_cleanup(false));
        writer.execute_batch("ROLLBACK").expect("unlock");
        db.begin_chat("new", &focus).expect("reconnect");
        db.begin_chat("reused", &focus).expect("follow-up");
        assert!(!db.retry_chat_cleanup(false));
        assert!(db.chat_focus("old").is_err());
        assert_eq!(db.chat_focus("new").expect("fresh scope"), focus);
        assert_eq!(db.chat_focus("reused").expect("new turn"), focus);
    }

    #[test]
    fn one_selected_frame_never_changes_a_namesake_in_another_frame() {
        let db = Db::in_memory().expect("db");
        let id = db.create("Two frames").expect("design").id;
        let html = "<div><span>Jenny</span></div><div><span>Jenny</span></div>";
        let plan = db
            .get(&id)
            .expect("design")
            .document
            .import_html(html, sheet_model::html::Target::Append { parent: None })
            .expect("html");
        let roots = plan.roots.clone();
        let db_doc = |rev| {
            let (n, d) = db.live_document(&id).expect("saved");
            assert_eq!(n, rev);
            d
        };
        db.apply(&id, 0, &Transaction::new("Seed", plan.operations), "editor").expect("seed");
        let doc = db_doc(1);
        let text = |root: &str| {
            doc.nodes
                .iter()
                .find(|(key, n)| matches!(n, Node::Text(_)) && inside(&doc, key, &HashSet::from([root])))
                .expect("child")
                .0
                .clone()
        };
        let (a, b) = (text(&roots[0]), text(&roots[1]));
        let patch = |id: String| Operation::NodePatch { id, patch: NodePatch::Text { text: "Jane".into() } };
        let author = "Claude#chat_one";
        let write = |ops| db.apply(&id, 1, &Transaction::new("rename", ops), author);
        let focus = EditorFocus { design_id: id.clone(), selection: vec![roots[0].clone()], page_id: None };
        db.begin_chat("chat_one", &focus).expect("freeze");
        db.set_editor_focus(&EditorFocus { selection: vec![roots[1].clone()], ..focus.clone() })
            .expect("move live selection");
        assert!(write(vec![patch(a.clone()), patch(b.clone())]).is_err());
        assert!(write(vec![Operation::PageSetName { name: Some("other".into()) }]).is_err());
        assert!(
            write(vec![Operation::NodeMove { id: a.clone(), parent_id: Some(roots[1].clone()), order: 3. }]).is_err()
        );
        assert_eq!(db_doc(1), doc);
        write(vec![patch(a.clone())]).expect("scoped edit");
        let after = db_doc(2);
        assert_ne!(after.nodes.get(&a), doc.nodes.get(&a));
        assert_eq!(after.nodes.get(&b), doc.nodes.get(&b));
        db.finish_chat("chat_one").expect("finish");
        assert!(db.apply(&id, 2, &Transaction::new("late", vec![patch(a)]), author).is_err());
    }

    #[test]
    fn stopped_turn_write_cannot_commit_under_next_turn_references() {
        let db = Db::in_memory().expect("db");
        let id = db.create("Two frames").expect("design").id;
        let html = "<div><span>Alpha</span></div><div><span>Beta</span></div>";
        let plan = db
            .get(&id)
            .expect("design")
            .document
            .import_html(html, sheet_model::html::Target::Append { parent: None })
            .expect("html");
        let roots = plan.roots.clone();
        db.apply(&id, 0, &Transaction::new("Seed", plan.operations), "editor").expect("seed");
        let (_, doc) = db.live_document(&id).expect("saved");
        let text_a = doc
            .nodes
            .iter()
            .find(|(key, n)| matches!(n, Node::Text(_)) && inside(&doc, key, &HashSet::from([roots[0].as_str()])))
            .expect("child")
            .0
            .clone();
        let patch = |value: &str| {
            Transaction::new(
                "rename",
                vec![Operation::NodePatch { id: text_a.clone(), patch: NodePatch::Text { text: value.into() } }],
            )
        };

        let turn1_focus = EditorFocus { design_id: id.clone(), selection: vec![roots[0].clone()], page_id: None };
        db.begin_chat("chat_one", &turn1_focus).expect("start turn 1");
        let (turn1, _) = db.chat_turn("chat_one").expect("turn 1");
        let stale_author = format!("Claude#chat_one@{turn1}");

        for next_selection in [vec![roots[1].clone()], vec![roots[0].clone()], Vec::new()] {
            db.finish_chat("chat_one").expect("stop");
            let next_focus = EditorFocus { design_id: id.clone(), selection: next_selection, page_id: None };
            db.begin_chat("chat_one", &next_focus).expect("start next turn");
            assert!(db.apply(&id, 1, &patch("Stale"), &stale_author).is_err());
            assert_eq!(db.live_document(&id).expect("unchanged").0, 1);
        }

        let (active_turn, _) = db.chat_turn("chat_one").expect("active turn");
        let active_author = format!("Claude#chat_one@{active_turn}");
        db.apply(&id, 1, &patch("Fresh"), &active_author).expect("active turn write");
        assert!(db.chat_owns_range(&id, "chat_one", 1, 2).expect("owns range"));
    }

    #[test]
    fn busy_finish_immediately_rejects_pending_writes_after_lock_release() {
        let dir = tempfile::tempdir().expect("library");
        let path = dir.path().join("chat.db");
        let db = Db::open(&path).expect("open");
        let second = Db::open(&path).expect("second db");
        let writer = rusqlite::Connection::open(&path).expect("locker");
        let id = db.create("One frame").expect("design").id;
        let plan = db
            .get(&id)
            .expect("design")
            .document
            .import_html("<div><span>Alpha</span></div>", sheet_model::html::Target::Append { parent: None })
            .expect("html");
        let root = plan.roots[0].clone();
        db.apply(&id, 0, &Transaction::new("Seed", plan.operations), "editor").expect("seed");
        let (_, doc) = db.live_document(&id).expect("saved");
        let text_a = doc.nodes.iter().find(|(_, n)| matches!(n, Node::Text(_))).expect("text").0.clone();
        let focus = EditorFocus { design_id: id.clone(), selection: vec![root], page_id: None };
        db.begin_chat("chat_busy", &focus).expect("start");
        let (turn, _) = db.chat_turn("chat_busy").expect("turn");
        let author = format!("Claude#chat_busy@{turn}");

        writer.execute_batch("BEGIN IMMEDIATE").expect("lock");
        assert!(db.finish_chat("chat_busy").expect_err("busy").is_busy());
        writer.execute_batch("ROLLBACK").expect("unlock");

        let tx = Transaction::new(
            "late",
            vec![Operation::NodePatch { id: text_a, patch: NodePatch::Text { text: "Late".into() } }],
        );
        assert!(db.apply(&id, 1, &tx, &author).is_err());
        assert!(second.apply(&id, 1, &tx, &author).is_err());
        assert_eq!(db.live_document(&id).expect("unchanged").0, 1);
    }

    #[test]
    fn override_edits_on_selected_instance_descendant_are_allowed() {
        let mut before = Document::empty("d", "Demo", 0.);
        let plan = before
            .import_html("<div><span>Hello</span><span>Other</span></div>", sheet_model::html::Target::Append { parent: None })
            .expect("html");
        let root = plan.roots[0].clone();
        before = before.apply(&Transaction::new("seed", plan.operations)).expect("seed").document;
        let texts: Vec<String> = before
            .nodes
            .iter()
            .filter_map(|(k, n)| matches!(n, Node::Text(_)).then(|| k.clone()))
            .collect();
        let (t1, t2) = (texts[0].clone(), texts[1].clone());
        let inst = sheet_model::Instance {
            id: "inst_1".into(),
            component_id: "comp_1".into(),
            root_id: root.clone(),
            bindings: Default::default(),
            overrides: Default::default(),
            props: Default::default(),
            source: None,
            populated: false,
        };
        before.instances.insert("inst_1".into(), inst);

        let mut after = before.clone();
        after.instances.get_mut("inst_1").expect("inst").overrides.insert(t1.clone(), sheet_model::Override::Text { text: "Updated".into() });
        check(&before, &after, &[t1.clone()]).expect("selected descendant override allowed");

        let mut outside_ov = before.clone();
        outside_ov.instances.get_mut("inst_1").expect("inst").overrides.insert(t2.clone(), sheet_model::Override::Text { text: "Other".into() });
        assert!(check(&before, &outside_ov, &[t1.clone()]).is_err());

        let mut prop_edit = before.clone();
        prop_edit.instances.get_mut("inst_1").expect("inst").props.insert("label".into(), sheet_model::PropValue::Text("x".into()));
        assert!(check(&before, &prop_edit, &[t1]).is_err());
    }
}
