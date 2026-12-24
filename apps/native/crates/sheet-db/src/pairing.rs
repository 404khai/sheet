//! The browsers paired with this library. Each holds a random token; only its hash is kept here.

use rusqlite::params;

use crate::{Db, DbError, now_ms, sql};

pub(crate) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS paired_browser (
    id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, token_hash BLOB NOT NULL UNIQUE, created_at INTEGER NOT NULL
);";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairedBrowser {
    pub id: String,
    /// What the browser calls itself, such as "Chrome on macOS".
    pub name: String,
    pub token_hash: Vec<u8>,
    pub created_at: i64,
}

impl Db {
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
