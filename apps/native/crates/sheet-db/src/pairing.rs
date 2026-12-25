//! The browsers paired with this library. Each holds a random token; only its hash is kept here.

use rusqlite::params;

use crate::{Db, DbError, LOCAL_USER, now_ms, sql};

pub(crate) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS paired_browser (
    id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, token_hash BLOB NOT NULL UNIQUE, created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS synced_browser (
    browser_id TEXT PRIMARY KEY NOT NULL REFERENCES paired_browser(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS pending_web_removal (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1), browser_id TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS browser_library_write (
    browser_id TEXT NOT NULL REFERENCES synced_browser(browser_id) ON DELETE CASCADE,
    seq INTEGER NOT NULL, design_id TEXT NOT NULL,
    PRIMARY KEY (browser_id, seq, design_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS web_device (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1), secret TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS public_design (
    design_id TEXT NOT NULL, user_id TEXT NOT NULL, PRIMARY KEY(design_id, user_id),
    FOREIGN KEY(design_id, user_id) REFERENCES design(id, user_id) ON DELETE CASCADE
);
CREATE TRIGGER IF NOT EXISTS hide_archived AFTER UPDATE OF archived_at ON design
WHEN NEW.archived_at IS NOT NULL BEGIN
    DELETE FROM public_design WHERE design_id = NEW.id AND user_id = NEW.user_id;
END;";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairedBrowser {
    pub id: String,
    /// What the browser calls itself, such as "Chrome on macOS".
    pub name: String,
    pub token_hash: Vec<u8>,
    pub created_at: i64,
    pub sync: bool,
}

impl PairedBrowser {
    pub const SESSION_MS: i64 = 7 * 24 * 60 * 60 * 1000;
    pub const REPLAY_MS: i64 = 30 * 24 * 60 * 60 * 1000;
}

impl Db {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn web_secret(&self, fresh: &str) -> Result<String, DbError> {
        self.conn.execute("INSERT OR IGNORE INTO web_device VALUES (1, ?1)", [fresh]).map_err(sql("register this library"))?;
        self.conn.query_row("SELECT secret FROM web_device WHERE singleton = 1", [], |r| r.get(0))
            .map_err(sql("read this library’s web key"))
    }

    pub fn is_public(&self, id: &str) -> Result<bool, DbError> {
        if let Some(public) = self.outbox.public(id) { return Ok(public); }
        self.conn.query_row("SELECT EXISTS(SELECT 1 FROM public_design WHERE design_id=?1 AND user_id=?2)",
            [id, LOCAL_USER], |r| r.get(0)).map_err(sql("read design visibility"))
    }

    pub fn public_designs(&self) -> Result<Vec<String>, DbError> {
        let mut found = self.conn.prepare_cached("SELECT design_id FROM public_design WHERE user_id=?1 ORDER BY design_id")
            .map_err(sql("list public designs"))?;
        found.query_map([LOCAL_USER], |r| r.get(0)).and_then(Iterator::collect).map_err(sql("read public designs"))
    }

    pub fn set_public(&self, id: &str, public: bool) -> Result<(), DbError> {
        if public {
            let changed = self.conn.execute(
                "INSERT INTO public_design SELECT id, user_id FROM design WHERE id=?1 AND user_id=?2 AND archived_at IS NULL
                 ON CONFLICT DO NOTHING", [id, LOCAL_USER]).map_err(sql("make design public"))?;
            if changed == 0 && !self.is_public(id)? { return Err(DbError::NotFound { design: id.into() }); }
        } else {
            self.conn.execute("DELETE FROM public_design WHERE design_id=?1 AND user_id=?2", [id, LOCAL_USER])
                .map_err(sql("make design private"))?;
        }
        self.signal_if_committed();
        Ok(())
    }

    pub fn pair_browser(&self, name: &str, token_hash: &[u8]) -> Result<PairedBrowser, DbError> {
        self.pair_browser_with_sync(name, token_hash, false)
    }

    pub fn pair_browser_with_sync(&self, name: &str, token_hash: &[u8], sync: bool) -> Result<PairedBrowser, DbError> {
        let paired = PairedBrowser { id: sheet_model::new_id("browser"), name: name.into(), token_hash: token_hash.into(), created_at: now_ms(), sync };
        let tx = self.conn.unchecked_transaction().map_err(sql("begin pairing"))?;
        let expired = paired.created_at - PairedBrowser::SESSION_MS;
        tx.execute("DELETE FROM paired_browser WHERE created_at <= ?1 AND
            (created_at <= ?2 OR id NOT IN (SELECT browser_id FROM synced_browser))",
            [expired, expired - PairedBrowser::REPLAY_MS]).map_err(sql("clear expired pairings"))?;
        tx.execute("INSERT INTO paired_browser (id, name, token_hash, created_at) VALUES (?1, ?2, ?3, ?4)", params![paired.id, paired.name, paired.token_hash, paired.created_at])
            .map_err(sql("pair the browser"))?;
        if sync {
            tx.execute("INSERT INTO synced_browser (browser_id) VALUES (?1)", [&paired.id]).map_err(sql("enable browser sync"))?;
        }
        tx.commit().map_err(sql("finish pairing"))?;
        Ok(paired)
    }

    /// Newest first.
    pub fn paired_browsers(&self) -> Result<Vec<PairedBrowser>, DbError> {
        let mut found = self.conn.prepare_cached(
            "SELECT id, name, token_hash, created_at, browser_id IS NOT NULL FROM paired_browser b
             LEFT JOIN synced_browser ON browser_id = id
             WHERE created_at > ?1 OR (browser_id IS NOT NULL AND created_at > ?2)
             ORDER BY created_at DESC, b.rowid DESC").map_err(sql("list paired browsers"))?;
        let since = now_ms() - PairedBrowser::SESSION_MS;
        found.query_map([since, since - PairedBrowser::REPLAY_MS], |r| Ok(PairedBrowser {
            id: r.get(0)?, name: r.get(1)?, token_hash: r.get(2)?, created_at: r.get(3)?, sync: r.get(4)?,
        }))
            .and_then(Iterator::collect).map_err(sql("read paired browsers"))
    }

    pub fn unpair_browser(&self, id: &str) -> Result<(), DbError> {
        let tx = self.conn.unchecked_transaction().map_err(sql("begin removing the browser"))?;
        tx.execute("INSERT OR REPLACE INTO pending_web_removal SELECT 1, browser_id FROM synced_browser WHERE browser_id = ?1",
            [id]).map_err(sql("schedule cloud removal"))?;
        tx.execute("DELETE FROM paired_browser WHERE id = ?1", [id]).map_err(sql("remove the browser"))?;
        tx.commit().map_err(sql("finish removing the browser"))
    }

    pub fn pending_web_removal(&self) -> Result<Option<String>, DbError> {
        use rusqlite::OptionalExtension;
        self.conn.query_row("SELECT browser_id FROM pending_web_removal", [], |r| r.get(0))
            .optional().map_err(sql("read pending cloud removal"))
    }

    pub fn confirm_web_removal(&self, id: &str) -> Result<(), DbError> {
        self.conn.execute("DELETE FROM pending_web_removal WHERE browser_id = ?1", [id])
            .map(|_| ()).map_err(sql("confirm cloud removal"))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn replay_create(&self, browser: &str, seq: i64, id: &str, name: &str) -> Result<(), DbError> {
        self.replay_library_write(browser, seq, id, || {
            if self.revision(id)?.is_some() {
                return Err(DbError::Invalid("This design ID is already in use. Keep the existing design and sync the new one separately.".into()));
            }
            self.create_as(id.to_owned(), name)?;
            if let Some(project) = self.current_project()? { self.link_project(id, &project.root)?; }
            Ok(())
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn replay_visibility(&self, browser: &str, seq: i64, id: &str, public: bool) -> Result<(), DbError> {
        self.replay_library_write(browser, seq, id, || {
            if self.live_design_revision(id)?.is_none() { return Err(DbError::NotFound { design: id.to_owned() }); }
            self.set_public(id, public)
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn replay_archive(&self, browser: &str, seq: i64, id: &str) -> Result<(), DbError> {
        self.replay_library_write(browser, seq, id, || {
            if self.live_design_revision(id)?.is_some() { self.set_archived(id, true)?; }
            Ok(())
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn replay_library_write(&self, browser: &str, seq: i64, id: &str, apply: impl FnOnce() -> Result<(), DbError>) -> Result<(), DbError> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate)
            .map_err(sql("start a synced library change"))?;
        let first = tx.execute(
            "INSERT OR IGNORE INTO browser_library_write (browser_id, seq, design_id) VALUES (?1, ?2, ?3)",
            params![browser, seq, id],
        ).map_err(sql("remember a synced library change"))?;
        if first == 0 { return Ok(()); }
        apply()?;
        tx.commit().map_err(sql("save a synced library change"))?;
        self.shared.signal();
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn a_late_confirmation_cannot_clear_a_newer_removal() {
    let db = Db::in_memory().expect("db");
    let a = db.pair_browser_with_sync("A", &[1; 32], true).expect("first");
    let b = db.pair_browser_with_sync("B", &[2; 32], true).expect("second");
    db.unpair_browser(&a.id).expect("remove first");
    db.unpair_browser(&b.id).expect("remove second");
    db.confirm_web_removal(&a.id).expect("old roster");
    assert_eq!(db.pending_web_removal().expect("pending"), Some(b.id.clone()));
    db.confirm_web_removal(&b.id).expect("new roster");
    assert_eq!(db.pending_web_removal().expect("done"), None);
}

#[cfg(test)]
#[test]
fn expired_sync_pairings_only_resume_for_the_replay_window() {
    let db = Db::in_memory().expect("db");
    db.pair_browser("Local", &[1; 32]).expect("local");
    let sync = db.pair_browser_with_sync("Cloud", &[2; 32], true).expect("sync");
    db.conn.execute("UPDATE paired_browser SET created_at = created_at - ?1", [PairedBrowser::SESSION_MS]).expect("expire");
    let saved = db.paired_browsers().expect("replay");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].id, sync.id);
    assert!(saved[0].sync);
    db.conn.execute("UPDATE paired_browser SET created_at = created_at - ?1", [PairedBrowser::REPLAY_MS]).expect("age");
    assert!(db.paired_browsers().expect("expired").is_empty());
    db.pair_browser("New", &[2; 32]).expect("expired hash cleared");
    assert!(!db.paired_browsers().expect("list")[0].sync);
}
