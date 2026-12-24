//! Earlier releases kept drafts inside a design. Each open one becomes a design of its own.
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use sheet_model::Document;

use crate::{DbError, LOCAL_USER, sql};

/// Copies drafts not seen before. The old rows stay, so an earlier release still finds them.
pub(super) fn migrate(conn: &Connection) -> Result<(), DbError> {
    let drafts: bool = conn
        .query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'design_draft')", [], |r| r.get(0))
        .map_err(sql("look for drafts"))?;
    if !drafts {
        return Ok(());
    }
    // No foreign key: deleting the copy must not bring it back.
    conn.execute_batch("CREATE TABLE IF NOT EXISTS draft_copy (draft_id TEXT PRIMARY KEY NOT NULL, design_id TEXT)").map_err(sql("track copied drafts"))?;
    if pending(conn)?.is_empty() {
        return Ok(());
    }
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate).map_err(sql("begin copying drafts"))?;
    for id in pending(&tx)? {
        let copy = copy(&tx, &id)?;
        tx.execute("INSERT INTO draft_copy (draft_id, design_id) VALUES (?1, ?2)", params![id, copy]).map_err(sql("record copied draft"))?;
    }
    tx.commit().map_err(sql("commit copying drafts"))
}

fn pending(conn: &Connection) -> Result<Vec<String>, DbError> {
    let mut stmt = conn
        .prepare(
            "SELECT b.id FROM design_draft b JOIN design d ON d.id = b.design_id AND d.user_id = b.user_id
             WHERE b.user_id = ?1 AND b.status IN ('active', 'proposed') AND d.archived_at IS NULL
               AND b.canvas_document IS NOT NULL AND b.canvas_document IS NOT b.base_canvas_document
               AND NOT EXISTS (SELECT 1 FROM draft_copy c WHERE c.draft_id = b.id)
             ORDER BY b.created_at, b.id",
        )
        .map_err(sql("find open drafts"))?;
    stmt.query_map([LOCAL_USER], |r| r.get(0)).and_then(Iterator::collect).map_err(sql("read open drafts"))
}

/// The new design's ID, or `None` for a draft this version cannot read.
fn copy(conn: &Connection, id: &str) -> Result<Option<String>, DbError> {
    let row = conn
        .query_row(
            "SELECT d.name, b.name, b.canvas_document, b.created_at, b.updated_at FROM design_draft b
             JOIN design d ON d.id = b.design_id AND d.user_id = b.user_id WHERE b.id = ?1 AND b.user_id = ?2",
            [id, LOCAL_USER],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?)),
        )
        .optional()
        .map_err(sql("read draft"))?;
    let Some((design, draft, json, created, updated)) = row else { return Ok(None) };
    let mut doc = match Document::parse(&json) {
        Ok(doc) => doc,
        Err(e) => {
            eprintln!("Sheet could not copy the draft “{draft}” of {design} ({e}). It stays in the database.");
            return Ok(None);
        }
    };
    doc.id = sheet_model::new_id("design");
    doc.name = format!("{design} (draft: {draft})");
    conn.execute(
        "INSERT INTO design (id, user_id, name, shapes, pages, canvas_version, canvas_document, revision, created_at, updated_at)
         VALUES (?1, ?2, ?3, '[]', '[]', 3, ?4, 1, ?5, ?6)",
        params![doc.id, LOCAL_USER, doc.name, doc.to_json(), created, updated],
    )
    .map_err(sql("save draft as a design"))?;
    Ok(Some(doc.id))
}

#[cfg(test)]
mod tests {
    use crate::{Db, Listing, LOCAL_USER};
    use crate::repository::tests::frame;
    use sheet_model::{Document, Operation, Transaction};

    /// The columns the copy reads, as earlier releases declared them.
    const OLD: &str = "CREATE TABLE design_draft (id text NOT NULL, design_id text NOT NULL, user_id text NOT NULL, name text NOT NULL,
        status text DEFAULT 'active' NOT NULL, base_canvas_document text, canvas_document text, created_at integer NOT NULL,
        updated_at integer NOT NULL, PRIMARY KEY (id, user_id),
        FOREIGN KEY (design_id, user_id) REFERENCES design (id, user_id) ON DELETE CASCADE)";

    #[test]
    fn open_drafts_become_designs_once() {
        let dir = tempfile::tempdir().expect("directory");
        let path = dir.path().join("sheet.db");
        let db = Db::open(&path).expect("open");
        let design = db.create("Checkout").expect("design").id;
        let base = Document::empty(design.clone(), "Checkout", 0.);
        let edited = base.apply(&Transaction::new("Frame", vec![Operation::NodeInsert { node: frame("Dark") }])).expect("edit").document;
        db.conn.execute_batch(OLD).expect("old table");
        for (id, status, document) in [
            ("dark", "active", edited.to_json()),
            ("sent", "proposed", edited.to_json()),
            ("done", "applied", edited.to_json()),
            ("dropped", "closed", edited.to_json()),
            ("untouched", "active", base.to_json()),
            ("broken", "active", "{".into()),
        ] {
            db.conn
                .execute(
                    "INSERT INTO design_draft VALUES (?1, ?2, ?3, ?1, ?4, ?5, ?6, 1, 2)",
                    rusqlite::params![id, design, LOCAL_USER, status, base.to_json(), document],
                )
                .expect("draft");
        }
        drop(db);

        let names = |db: &Db| {
            let mut names: Vec<_> = db.design_heads(Listing::Active).expect("list").into_iter().map(|d| d.name).collect();
            names.sort();
            names
        };
        let db = Db::open(&path).expect("upgrade");
        assert_eq!(names(&db), ["Checkout", "Checkout (draft: dark)", "Checkout (draft: sent)"]);
        let copy = db.design_heads(Listing::Active).expect("list").into_iter().find(|d| d.name.ends_with("dark)")).expect("copy");
        let doc = db.current_design(&copy.id).expect("document").1;
        assert_eq!((doc.nodes.len(), doc.id.as_str(), copy.updated_at), (1, copy.id.as_str(), 2));

        db.delete_confirmed(&copy.id).expect("delete");
        drop(db);
        let db = Db::open(&path).expect("again");
        assert_eq!(names(&db), ["Checkout", "Checkout (draft: sent)"], "a deleted copy stays deleted");
        let kept: i64 = db.conn.query_row("SELECT count(*) FROM design_draft", [], |r| r.get(0)).expect("count");
        assert_eq!(kept, 6);
    }
}
