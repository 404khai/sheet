//! The browsers paired with this library. Each holds a random token; only its hash is kept here.

use rusqlite::params;

use crate::{Db, DbError, LOCAL_USER, now_ms, sql};

pub(crate) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS paired_browser (
    id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, token_hash BLOB NOT NULL UNIQUE, created_at INTEGER NOT NULL
);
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
        let paired = PairedBrowser { id: sheet_model::new_id("browser"), name: name.into(), token_hash: token_hash.into(), created_at: now_ms() };
        self.conn.execute("INSERT INTO paired_browser (id, name, token_hash, created_at) VALUES (?1, ?2, ?3, ?4)", params![paired.id, paired.name, paired.token_hash, paired.created_at])
            .map_err(sql("pair the browser"))?;
        Ok(paired)
    }

    /// Newest first.
    pub fn paired_browsers(&self) -> Result<Vec<PairedBrowser>, DbError> {
        let mut found = self.conn.prepare_cached("SELECT id, name, token_hash, created_at FROM paired_browser ORDER BY created_at DESC, rowid DESC").map_err(sql("list paired browsers"))?;
        found.query_map([], |r| Ok(PairedBrowser { id: r.get(0)?, name: r.get(1)?, token_hash: r.get(2)?, created_at: r.get(3)? }))
            .and_then(Iterator::collect).map_err(sql("read paired browsers"))
    }

    pub fn unpair_browser(&self, id: &str) -> Result<(), DbError> {
        self.conn.execute("DELETE FROM paired_browser WHERE id = ?1", [id]).map(|_| ()).map_err(sql("remove the browser"))
    }
}
