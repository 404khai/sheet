//! Branches (drafts): an isolated copy of Main that is proposed, compared with a three-way
//! merge, and applied or closed. `active` → `proposed` → `applied` | `closed`.

use std::collections::BTreeMap;
use std::sync::Arc;

use rusqlite::{OptionalExtension, params};
use sheet_model::merge::{Conflict, Side, Summary, merge};
use sheet_model::{Document, Transaction};

use crate::{Applied, Db, DbError, LOCAL_USER, now_ms, sql};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Active,
    Proposed,
    Applied,
    Closed,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Active => "active",
            Status::Proposed => "proposed",
            Status::Applied => "applied",
            Status::Closed => "closed",
        }
    }
    fn parse(s: &str) -> Status {
        match s {
            "proposed" => Status::Proposed,
            "applied" => Status::Applied,
            "closed" => Status::Closed,
            _ => Status::Active,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub id: String,
    pub name: String,
    /// A design rename imported from Git. Other drafts follow Main's name.
    pub proposed_name: Option<String>,
    pub description: String,
    pub status: Status,
    pub base_revision: i64,
    pub revision: i64,
    pub proposed_at: Option<i64>,
    pub applied_at: Option<i64>,
    pub closed_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug)]
pub struct Comparison {
    pub draft: Draft,
    pub main_revision: i64,
    pub main_name: String,
    pub summary: Summary,
    pub conflicts: Vec<Conflict>,
    pub unresolved: Vec<String>,
}

pub enum BranchApply {
    Applied { revision: i64, version_id: String, document: Document },
    Unresolved { unresolved: Vec<String>, conflicts: Vec<Conflict> },
}

const COLUMNS: &str = "id, name, description, status, base_revision, revision, proposed_at, applied_at, closed_at, created_at, updated_at, proposed_name";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Draft> {
    Ok(Draft {
        id: r.get(0)?,
        name: r.get(1)?,
        description: r.get(2)?,
        status: Status::parse(&r.get::<_, String>(3)?),
        base_revision: r.get(4)?,
        revision: r.get(5)?,
        proposed_at: r.get(6)?,
        applied_at: r.get(7)?,
        closed_at: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
        proposed_name: r.get(11)?,
    })
}

fn parse(design: &str, json: Option<String>) -> Result<Document, DbError> {
    let json = json.ok_or_else(|| DbError::NoDocument { design: design.into() })?;
    Document::parse(&json).map_err(|source| DbError::Document { design: design.into(), source })
}

fn conflict(design: &str, detail: impl Into<String>) -> DbError {
    DbError::Branch { design: design.into(), detail: detail.into() }
}

/// Ordinary drafts follow Main's current name. A proposed rename is independent
/// of its Git connection and survives editing the draft or disconnecting it.
pub(super) fn migrate(conn: &rusqlite::Connection) -> Result<(), DbError> {
    let missing = |column: &str| conn.query_row(
        "SELECT NOT EXISTS (SELECT 1 FROM pragma_table_info('design_draft') WHERE name=?1)",
        [column], |r| r.get::<_, bool>(0),
    ).map_err(sql("check draft rename schema"));
    if missing("fork_source")? {
        let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate).map_err(sql("begin draft migration"))?;
        if missing("proposed_name")? {
            tx.execute("ALTER TABLE design_draft ADD COLUMN proposed_name TEXT", []).map_err(sql("add proposed design names"))?;
        }
        // Old servers silently substitute Main's name for a proposal. Abort their
        // entire apply transaction rather than losing the rename on downgrade.
        if missing("reviewed_main_name")? {
            tx.execute_batch(
                "ALTER TABLE design_draft ADD COLUMN reviewed_main_name TEXT;
                 CREATE TRIGGER require_rename_review BEFORE UPDATE OF status ON design_draft
                 WHEN NEW.status='applied' AND OLD.proposed_name IS NOT NULL AND NEW.reviewed_main_name IS NULL
                 BEGIN SELECT RAISE(ABORT, 'Update Sheet to review the proposed rename before applying this draft.'); END;"
            ).map_err(sql("protect draft rename review"))?;
        }
        // Legacy forks copy the base revision, but omit both their parent
        // and its proposed name. They can be indistinguishable from a new
        // draft off Main. Require an explicit source when this is ambiguous.
        if missing("fork_source")? {
            tx.execute_batch(
                "ALTER TABLE design_draft ADD COLUMN fork_source TEXT;
                 CREATE TRIGGER require_rename_fork BEFORE INSERT ON design_draft
                 WHEN NEW.fork_source IS NULL AND NEW.proposed_name IS NULL AND EXISTS (
                    SELECT 1 FROM design_draft WHERE design_id=NEW.design_id AND user_id=NEW.user_id
                    AND base_revision=NEW.base_revision AND proposed_name IS NOT NULL)
                 BEGIN SELECT RAISE(ABORT, 'Update Sheet before creating this branch to preserve the proposed rename.'); END;"
            ).map_err(sql("protect draft renames on fork"))?;
        }
        tx.commit().map_err(sql("commit draft migration"))?;
    }
    Ok(())
}

impl Db {
    pub fn drafts(&self, design: &str) -> Result<Vec<Draft>, DbError> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {COLUMNS} FROM design_draft WHERE design_id = ?1 AND user_id = ?2 ORDER BY updated_at DESC"))
            .map_err(sql("list branches"))?;
        let rows = stmt.query_map(params![design, LOCAL_USER], row).map_err(sql("list branches"))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(sql("read branches"))
    }

    pub fn draft(&self, design: &str, id: &str) -> Result<(Draft, Document, Document), DbError> {
        let found = self
            .conn
            .query_row(
                &format!("SELECT {COLUMNS}, base_canvas_document, canvas_document FROM design_draft WHERE id = ?1 AND design_id = ?2 AND user_id = ?3"),
                params![id, design, LOCAL_USER],
                |r| Ok((row(r)?, r.get::<_, Option<String>>(12)?, r.get::<_, Option<String>>(13)?)),
            )
            .optional()
            .map_err(sql("read branch"))?;
        let (draft, base, doc) = found.ok_or_else(|| DbError::NotFound { design: format!("{design} branch {id}") })?;
        let mut base = parse(design, base)?;
        let mut doc = parse(design, doc)?;
        if let Some(name) = &draft.proposed_name {
            doc.name.clone_from(name);
        } else {
            doc.name = self.design_name(design)?;
            base.name.clone_from(&doc.name);
        }
        Ok((draft, base, doc))
    }

    /// A branch's working document. Only merges and comparisons need the base as well.
    pub fn current_draft(&self, design: &str, id: &str) -> Result<(Draft, Arc<Document>), DbError> {
        self.read_current_draft(design, id, false)
    }

    pub(super) fn read_current_draft(&self, design: &str, id: &str, live: bool) -> Result<(Draft, Arc<Document>), DbError> {
        let cached = self.shared.latest(design, Some(id));
        let revision = cached.as_ref().map(|(rev, _)| *rev);
        let filter = if live {
            "AND status IN ('active', 'proposed') AND EXISTS (
                SELECT 1 FROM design WHERE id = ?2 AND user_id = ?3 AND archived_at IS NULL)"
        } else { "" };
        let query = format!("SELECT {COLUMNS}, CASE WHEN revision = ?4 THEN NULL ELSE canvas_document END,
            coalesce(proposed_name, (SELECT name FROM design WHERE id = ?2 AND user_id = ?3))
            FROM design_draft WHERE id = ?1 AND design_id = ?2 AND user_id = ?3 {filter}");
        let found = self.conn.prepare_cached(&query).and_then(|mut stmt| {
            stmt.query_row(params![id, design, LOCAL_USER, revision], |r| Ok((row(r)?, r.get(12)?, r.get::<_, String>(13)?))).optional()
        }).map_err(sql("read current branch"))?;
        let (draft, json, name) = found.ok_or_else(|| DbError::NotFound { design: format!("{design} branch {id}") })?;
        let mut doc = match cached {
            Some((rev, doc)) if rev == draft.revision => doc,
            _ => self.shared.remember(design, Some(id), draft.revision, Arc::new(parse(design, json)?)),
        };
        if doc.name != name {
            Arc::make_mut(&mut doc).name = name;
        }
        Ok((draft, doc))
    }

    /// The branch's revision alone, cheap enough to poll.
    pub fn draft_revision(&self, design: &str, id: &str) -> Result<Option<i64>, DbError> {
        self.conn.prepare_cached("SELECT revision FROM design_draft INDEXED BY draft_revision_idx WHERE id = ?1 AND design_id = ?2 AND user_id = ?3")
            .and_then(|mut stmt| stmt.query_row(params![id, design, LOCAL_USER], |r| r.get(0)).optional())
            .map_err(sql("read branch revision"))
    }

    /// A branch of Main as it is now.
    pub fn create_draft(&self, design: &str, name: &str) -> Result<Draft, DbError> {
        self.create_draft_from(design, name, None)
    }

    /// A branch of Main (`from` = None) or of another branch, as it is now. A branch of a
    /// branch shares its parent's base, so applying it to Main brings the parent's work along.
    pub fn create_draft_from(&self, design: &str, name: &str, from: Option<&str>) -> Result<Draft, DbError> {
        let (base, doc, base_revision, proposed_name) = match from {
            None => {
                let main = self.get(design)?;
                (main.document.to_json(), main.document.to_json(), main.summary.revision, None)
            }
            Some(parent) => {
                let (p, base, doc) = self.draft(design, parent)?;
                (base.to_json(), doc.to_json(), p.base_revision, p.proposed_name)
            }
        };
        let id = sheet_model::new_id("draft");
        let now = now_ms();
        self.conn
            .execute(
                "INSERT INTO design_draft (id, design_id, user_id, name, description, status, base_shapes, shapes, base_pages, pages, canvas_version, base_canvas_version, base_canvas_document, canvas_document, base_revision, revision, created_at, updated_at, proposed_name, fork_source)
                 VALUES (?1, ?2, ?3, ?4, '', 'active', '[]', '[]', '[]', '[]', 3, 3, ?5, ?6, ?7, 0, ?8, ?8, ?9, ?10)",
                params![id, design, LOCAL_USER, name, base, doc, base_revision, now, proposed_name, from.unwrap_or("main")],
            )
            .map_err(sql("create branch"))?;
        Ok(Draft { id, name: name.into(), proposed_name, description: String::new(), status: Status::Active, base_revision, revision: 0, proposed_at: None, applied_at: None, closed_at: None, created_at: now, updated_at: now })
    }

    /// Puts commit `version`'s document back on an active branch, if the branch is still at
    /// `expected`. The check and the write share one transaction: a status change does not
    /// advance the revision, so the revision alone cannot show that the branch was frozen.
    pub fn restore_draft_version(&self, design: &str, id: &str, version: &str, expected: i64) -> Result<(i64, Document), DbError> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate).map_err(sql("begin branch restore"))?;
        let (draft, current) = self.current_draft(design, id)?;
        if draft.status != Status::Active {
            return Err(conflict(design, format!("branch `{}` is {}; only an active branch can check out a commit (reopen it first)", draft.name, draft.status.as_str())));
        }
        let mut doc = self.read_version(version, Some(design), Some(id))?;
        doc.name.clone_from(&current.name);
        let changed = tx
            .execute(
                "UPDATE design_draft SET canvas_document = ?1, revision = revision + 1, updated_at = ?2 WHERE id = ?3 AND design_id = ?4 AND user_id = ?5 AND revision = ?6 AND status = 'active'",
                params![doc.to_json(), now_ms(), id, design, LOCAL_USER, expected],
            )
            .map_err(sql("restore branch commit"))?;
        if changed != 1 {
            return Err(DbError::Conflict { design: design.into(), expected, actual: draft.revision });
        }
        tx.commit().map_err(sql("commit branch restore"))?;
        self.shared.signal();
        Ok((expected + 1, doc))
    }

    /// Moves a branch between statuses; refused from any status not in `from`.
    pub fn transition_draft(&self, design: &str, id: &str, from: &[Status], to: Status, description: Option<&str>) -> Result<Draft, DbError> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate).map_err(sql("begin branch status change"))?;
        let draft = self.set_draft_status(design, id, from, to, description)?;
        if matches!(to, Status::Active | Status::Closed) {
            self.finish_branch_comments(design, id, None)?;
        }
        tx.commit().map_err(sql("commit branch status change"))?;
        self.shared.signal();
        Ok(draft)
    }

    /// Never discard edits that arrived while the confirmation was on screen.
    pub fn discard_reviewed_draft(&self, design: &str, reviewed: &Draft) -> Result<(), DbError> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate).map_err(sql("begin discard draft"))?;
        let current = self.set_draft_status(design, &reviewed.id, &[Status::Active, Status::Proposed], Status::Closed, None)?;
        if current.revision != reviewed.revision {
            return Err(conflict(design, "the draft changed during review. Review the new changes before discarding it"));
        }
        self.finish_branch_comments(design, &current.id, None)?;
        tx.commit().map_err(sql("commit discard draft"))?;
        self.shared.signal();
        Ok(())
    }

    pub(crate) fn set_draft_status(&self, design: &str, id: &str, from: &[Status], to: Status, description: Option<&str>) -> Result<Draft, DbError> {
        let (draft, _, _) = self.draft(design, id)?;
        if !from.contains(&draft.status) {
            return Err(conflict(design, format!("branch `{}` is {} and cannot become {}", draft.name, draft.status.as_str(), to.as_str())));
        }
        let now = now_ms();
        let proposed = match to {
            Status::Proposed => Some(now),
            Status::Active => None,
            _ => draft.proposed_at,
        };
        let closed = match to {
            Status::Closed => Some(now),
            Status::Active => None,
            _ => draft.closed_at,
        };
        let description = description.map(str::to_owned).unwrap_or(draft.description.clone());
        self.conn
            .execute(
                "UPDATE design_draft SET status = ?1, description = ?2, proposed_at = ?3, closed_at = ?4, updated_at = ?5 WHERE id = ?6 AND design_id = ?7 AND user_id = ?8",
                params![to.as_str(), description, proposed, closed, now, id, design, LOCAL_USER],
            )
            .map_err(sql("change branch status"))?;
        Ok(Draft { status: to, description, proposed_at: proposed, closed_at: closed, updated_at: now, ..draft })
    }

    /// Applies `tx` to an active branch at `expected` (the branch's own revision).
    pub fn apply_draft_tx(&self, design: &str, id: &str, expected: i64, tx: &Transaction) -> Result<Applied, DbError> {
        self.apply_draft_tx_as(design, id, expected, tx, "editor")
    }

    pub fn apply_draft_tx_as(&self, design: &str, id: &str, expected: i64, tx: &Transaction, author: &str) -> Result<Applied, DbError> {
        self.apply_canvas(design, Some(id), expected, tx, author, None)
    }

    pub(super) fn apply_draft_locked(&self, design: &str, id: &str, expected: i64, tx: &Transaction, author: &str) -> Result<Applied, DbError> {
        self.apply_draft_progress_locked(design, id, expected, tx, author, &mut |_, _| {})
    }

    pub(super) fn apply_draft_progress_locked(&self, design: &str, id: &str, expected: i64, tx: &Transaction, author: &str, progress: &mut dyn FnMut(usize, usize)) -> Result<Applied, DbError> {
        let target = format!("draft:{id}");
        if let Some(revision) = self.duplicate_revision(design, &target, tx)? {
            return Ok(Applied::Duplicate { revision });
        }
        let (draft, doc) = self.current_draft(design, id)?;
        if draft.status != Status::Active {
            return Err(conflict(design, format!("branch `{}` is {}; only an active branch takes edits (reopen it first)", draft.name, draft.status.as_str())));
        }
        if draft.revision != expected {
            return Ok(Applied::Stale { revision: draft.revision });
        }
        let result = (*doc).clone().apply_indexed_with_progress(tx, progress).map_err(|(operation, source)| DbError::Apply { design: design.into(), operation, source })?;
        let changed_rows = self
            .conn
            .execute(
                "UPDATE design_draft SET canvas_document = ?1, revision = revision + 1, updated_at = ?2 WHERE id = ?3 AND design_id = ?4 AND user_id = ?5 AND revision = ?6",
                params![result.document.to_json(), now_ms(), id, design, LOCAL_USER, expected],
            )
            .map_err(sql("save branch"))?;
        if changed_rows != 1 {
            return Ok(Applied::Stale { revision: expected + 1 });
        }
        self.conn.execute(
            "INSERT INTO canvas_transaction (design_id, user_id, target_key, transaction_id, base_revision, revision, \"transaction\", created_at, author_user_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![design, LOCAL_USER, target, tx.id, expected, expected + 1, serde_json::to_string(tx).map_err(|e| DbError::Invalid(e.to_string()))?, now_ms(), author],
        ).map_err(sql("log branch transaction"))?;
        let mut changed: Vec<String> = result.changed.into_iter().collect();
        changed.sort();
        Ok(Applied::Applied { revision: expected + 1, changed, document: Arc::new(result.document), inverse: result.inverse })
    }

    pub fn compare_draft(&self, design: &str, id: &str) -> Result<Comparison, DbError> {
        self.review_draft(design, id).map(|(comparison, _, _)| comparison)
    }

    /// Include the exact base and proposal used for a review. A second read
    /// could describe changes from a different revision than the Apply button.
    pub fn review_draft(&self, design: &str, id: &str) -> Result<(Comparison, Document, Document), DbError> {
        let main = self.get(design)?;
        let (draft, base, doc) = self.draft(design, id)?;
        let merged = merge(&base, &main.document, &doc, &BTreeMap::new()).map_err(|source| DbError::Document { design: design.into(), source })?;
        let summary = sheet_model::merge::summary(&base, &doc);
        Ok((Comparison { draft, main_revision: main.summary.revision, main_name: main.summary.name, summary, conflicts: merged.conflicts, unresolved: merged.unresolved }, base, doc))
    }

    /// Merges the branch into Main when both are still at the reviewed revisions and every
    /// conflict has a resolution; records a version before and after.
    pub fn apply_draft(&self, design: &str, id: &str, expected_main: i64, expected_draft: i64, expected_main_name: Option<&str>, resolutions: &BTreeMap<String, Side>) -> Result<BranchApply, DbError> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate).map_err(sql("begin branch apply"))?;
        let main = self.get(design)?;
        let (draft, base, doc) = self.draft(design, id)?;
        if main.summary.revision != expected_main || draft.revision != expected_draft {
            return Err(conflict(design, "Main or the branch changed during review; compare again and apply with the new revisions"));
        }
        // Renaming Main does not advance its canvas revision.
        if draft.proposed_name.is_some() && expected_main_name != Some(main.summary.name.as_str()) {
            return Err(conflict(design, "the reviewed name on Main is missing or out of date. Compare the draft again before applying"));
        }
        if !matches!(draft.status, Status::Active | Status::Proposed) {
            return Err(conflict(design, format!("branch `{}` is already {}", draft.name, draft.status.as_str())));
        }
        let merged = merge(&base, &main.document, &doc, resolutions).map_err(|source| DbError::Document { design: design.into(), source })?;
        if !merged.unresolved.is_empty() {
            return Ok(BranchApply::Unresolved { unresolved: merged.unresolved, conflicts: merged.conflicts });
        }
        main.document.check_merge_locks(&merged.document).map_err(|source| DbError::Apply { design: design.into(), operation: None, source })?;
        let before = format!("Before applying: {}", draft.name);
        self.save_version(design, &before, &main.document)?;
        let revision = self.save(design, &merged.document, expected_main)?;
        if merged.document.name != main.summary.name {
            self.rename(design, &merged.document.name)?;
        }
        let version_id = self.save_version(design, &format!("Applied branch: {}", draft.name), &merged.document)?;
        let now = now_ms();
        self.conn
            .execute(
                "UPDATE design_draft SET status = 'applied', applied_at = ?1, applied_version_id = ?2, updated_at = ?1,
                 reviewed_main_name = ?6 WHERE id = ?3 AND design_id = ?4 AND user_id = ?5",
                params![now, version_id, id, design, LOCAL_USER, expected_main_name],
            )
            .map_err(sql("mark branch applied"))?;
        self.finish_branch_comments(design, id, Some(&version_id))?;
        self.accept_checkpoint(design, id, &version_id, &merged.document)?;
        tx.commit().map_err(sql("commit branch apply"))?;
        self.shared.signal();
        Ok(BranchApply::Applied { revision, version_id, document: merged.document })
    }
}

/// `"main"` / `"draft"` choices keyed by conflict id, as the tools take them.
pub fn resolutions(choices: &BTreeMap<String, String>) -> BTreeMap<String, Side> {
    choices.iter().map(|(k, v)| (k.clone(), if v == "draft" { Side::Branch } else { Side::Main })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_model::Operation;
    use sheet_model::frames::{FrameSpec, frame_node};

    #[test]
    fn branch_edit_propose_and_apply() {
        let Ok(db) = Db::in_memory() else { panic!("db") };
        let Ok(d) = db.create("Card") else { panic!("create") };
        let Ok(b) = db.create_draft(&d.id, "Try blue") else { panic!("branch") };
        let node = frame_node(FrameSpec { parent: None, order: 1.0, name: "F", width: 10.0, height: 10.0, left: 0.0, top: 0.0 });
        let tx = Transaction::new("Add", vec![Operation::NodeInsert { node }]);
        assert!(matches!(db.apply_draft_tx(&d.id, &b.id, 0, &tx), Ok(Applied::Applied { revision: 1, .. })));
        // Main is untouched until the branch is applied.
        assert_eq!(db.get(&d.id).map(|r| r.document.node_count()).ok(), Some(0));
        assert!(db.transition_draft(&d.id, &b.id, &[Status::Active], Status::Proposed, Some("ready")).is_ok());
        assert!(matches!(db.apply_draft_tx(&d.id, &b.id, 0, &tx), Ok(Applied::Duplicate { revision: 1 })));
        let fresh = Transaction::new("Unrecorded edit", Vec::new());
        assert!(db.apply_draft_tx(&d.id, &b.id, 1, &fresh).is_err(), "a proposed branch is frozen");
        let Ok(cmp) = db.compare_draft(&d.id, &b.id) else { panic!("compare") };
        assert_eq!((cmp.summary.added, cmp.unresolved.len()), (1, 0));
        let Ok(BranchApply::Applied { revision, .. }) = db.apply_draft(&d.id, &b.id, cmp.main_revision, 1, None, &BTreeMap::new()) else { panic!("apply") };
        assert_eq!(revision, 1);
        assert_eq!(db.get(&d.id).map(|r| r.document.node_count()).ok(), Some(1));
        assert_eq!(db.versions(&d.id).map(|v| v.len()).ok(), Some(2));
        assert!(db.transition_draft(&d.id, &b.id, &[Status::Active, Status::Proposed], Status::Closed, None).is_err(), "applied is final");
    }

    #[test]
    fn branch_commits_nested_branches_and_checkout() {
        let Ok(db) = Db::in_memory() else { panic!("db") };
        let Ok(d) = db.create("Card") else { panic!("create") };
        let Ok(a) = db.create_draft(&d.id, "A") else { panic!("branch") };
        let node = frame_node(FrameSpec { parent: None, order: 1.0, name: "F", width: 10.0, height: 10.0, left: 0.0, top: 0.0 });
        let tx = Transaction::new("Add", vec![Operation::NodeInsert { node }]);
        let Ok(Applied::Applied { document, .. }) = db.apply_draft_tx(&d.id, &a.id, 0, &tx) else { panic!("edit") };
        // A branch's first commit counts from where it branched, and stays off Main's history.
        let Ok(Some(c1)) = db.commit(&d.id, Some(&a.id), "Add frame", &document, true) else { panic!("commit") };
        assert_eq!((c1.added, c1.removed), (1, 0));
        assert!(matches!(db.commit(&d.id, Some(&a.id), "Again", &document, true), Ok(None)));
        assert_eq!(db.commits(&d.id, Some(&a.id)).map(|v| v.len()).ok(), Some(1));
        assert_eq!(db.versions(&d.id).map(|v| v.len()).ok(), Some(0));
        // A branch of A starts from A's work and shares A's base with Main.
        let Ok(b) = db.create_draft_from(&d.id, "B", Some(&a.id)) else { panic!("nested") };
        let Ok((_, base, doc)) = db.draft(&d.id, &b.id) else { panic!("read") };
        assert_eq!((base.node_count(), doc.node_count()), (0, 1));
        assert_eq!(db.compare_draft(&d.id, &b.id).map(|c| c.summary.added).ok(), Some(1));
        // Checking out an older commit on A writes it as A's next revision.
        let empty = Transaction::new("Clear", vec![Operation::NodeDelete { id: document.nodes.keys().next().cloned().unwrap_or_default() }]);
        assert!(db.apply_draft_tx(&d.id, &a.id, 1, &empty).is_ok());
        let Ok((rev, back)) = db.restore_draft_version(&d.id, &a.id, &c1.id, 2) else { panic!("checkout") };
        assert_eq!((rev, back.node_count()), (3, 1));
        assert!(db.restore_draft_version(&d.id, &a.id, &c1.id, 2).is_err(), "a stale revision is refused");
    }

    /// Another window's connection, holding an uncommitted write to the branch.
    struct Rival {
        db: Db,
        design: String,
        draft: String,
    }

    thread_local! {
        static RIVAL: std::cell::RefCell<Option<Rival>> = const { std::cell::RefCell::new(None) };
    }

    /// SQLite calls this when the restore first needs the write lock the rival holds. That is
    /// after any read made outside a write transaction, so the rival commits at the worst moment
    /// without threads or sleeps.
    fn rival_commits(_: i32) -> bool {
        RIVAL.with_borrow(|rival| rival.as_ref().is_some_and(|r| r.db.conn.execute_batch("COMMIT").is_ok()))
    }

    /// Restores a branch's first version while `rival` commits a write to the same branch.
    fn restore_during(rival: impl FnOnce(&Rival)) -> (Result<(i64, Document), DbError>, Draft, usize) {
        let dir = tempfile::tempdir().expect("library");
        let path = dir.path().join("sheet.db");
        let db = Db::open(&path).expect("editor");
        let design = db.create("Card").expect("design").id;
        let draft = db.create_draft(&design, "Try blue").expect("branch").id;
        let (_, empty) = db.current_draft(&design, &draft).expect("branch");
        let version = db.commit(&design, Some(&draft), "Empty", &empty, false).expect("save").expect("version").id;
        db.apply_draft_tx(&design, &draft, 0, &add_frame("Later work")).expect("edit");

        let other = Rival { db: Db::open_worker(&path).expect("another window"), design, draft };
        other.db.conn.execute_batch("BEGIN IMMEDIATE").expect("take the write lock");
        rival(&other);
        let (design, draft) = (other.design.clone(), other.draft.clone());
        RIVAL.set(Some(other));
        db.conn.busy_handler(Some(rival_commits)).expect("wait for the rival");
        let restored = db.restore_draft_version(&design, &draft, &version, 1);
        let rival = RIVAL.take().expect("rival");
        assert!(rival.db.conn.is_autocommit(), "the restore must have waited for the rival's commit");
        let (after, doc) = rival.db.current_draft(&design, &draft).expect("branch");
        (restored, after, doc.node_count())
    }

    fn add_frame(name: &str) -> Transaction {
        let node = frame_node(FrameSpec { parent: None, order: 1.0, name, width: 10.0, height: 10.0, left: 0.0, top: 0.0 });
        Transaction::new("Add", vec![Operation::NodeInsert { node }])
    }

    #[test]
    fn restoring_a_branch_cannot_change_work_frozen_by_another_connection() {
        for to in [Status::Proposed, Status::Closed] {
            let (restored, after, nodes) = restore_during(|r| {
                r.db.set_draft_status(&r.design, &r.draft, &[Status::Active], to, None).expect("change status");
            });
            assert_eq!((after.status, after.revision, nodes), (to, 1, 1), "the frozen branch was rewritten");
            let Err(DbError::Branch { detail, .. }) = restored else { panic!("expected a refusal that names the status, got {restored:?}") };
            assert!(detail.contains(to.as_str()) && detail.contains("reopen"), "{detail}");
        }
    }

    #[test]
    fn restoring_a_branch_reports_the_revision_another_connection_just_saved() {
        let (restored, after, nodes) = restore_during(|r| {
            r.db.apply_draft_locked(&r.design, &r.draft, 1, &add_frame("Agent"), "agent").expect("edit");
        });
        assert_eq!((after.revision, nodes), (2, 2), "the newer edit was overwritten");
        assert!(matches!(restored, Err(DbError::Conflict { expected: 1, actual: 2, .. })), "{restored:?}");
    }
}
