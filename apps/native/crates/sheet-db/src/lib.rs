//! The SQLite file: the same tables the TS server migrated, so one file serves both apps.
//!
//! One local user (`local`). Writes to a design compare-and-swap on `revision`, so two
//! writers (the editor and an agent) never silently overwrite each other.

#![forbid(unsafe_code)]

pub mod b64;
mod asset_files;
mod drafts;
mod snapshots;
mod chat;
#[cfg(target_os = "linux")]
pub mod watch;
#[cfg(target_os = "linux")]
use watch::process_start;
#[cfg(target_os = "macos")]
use sheet_appkit::process_start;
pub mod comments;
pub mod frame_grids;
pub mod guides;
pub mod figma;
pub mod remote;
mod pairing;
pub mod repository;

use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(target_arch = "wasm32")]
use web_time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use sheet_model::Document;

use remote::{AssetInfo, Edit, Outgoing};

pub const LOCAL_USER: &str = "local";
/// The `page_key` that stands for Page 1, which has no node id.
const PAGE_ONE_KEY: &str = "";
/// Older releases also logged edits to drafts under other keys.
const MAIN: &str = "main";

#[derive(Debug)]
pub enum DbError {
    Open { path: PathBuf, source: rusqlite::Error },
    Sql { op: &'static str, source: rusqlite::Error },
    NotFound { design: String },
    NoDocument { design: String },
    Document { design: String, source: sheet_model::ParseError },
    Conflict { design: String, expected: i64, actual: i64 },
    NotArchived { design: String },
    Apply { design: String, operation: Option<usize>, source: sheet_model::ApplyError },
    /// Input refused before anything was written; the message says why.
    Invalid(String),
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbError::Open { path, source } => write!(f, "could not open the database at {} ({source}). Check the folder exists and is writable", path.display()),
            DbError::Sql { op, source } => write!(f, "{op} failed in SQLite ({source}); nothing was written"),
            DbError::NotFound { design } => write!(f, "design `{design}` does not exist (it may have been deleted)"),
            DbError::NoDocument { design } => write!(f, "design `{design}` has no canvas document; it is a legacy design this app cannot open"),
            DbError::Document { design, source } => write!(f, "design `{design}`: {source}"),
            DbError::Conflict { design, expected, actual } => write!(f, "design `{design}` changed elsewhere (revision {actual}, expected {expected}); your change was not saved. Reload and apply it again"),
            DbError::NotArchived { design } => write!(f, "design `{design}` is not archived; archive it before deleting it for good"),
            DbError::Apply { design, operation, source } => {
                write!(f, "design `{design}`: ")?;
                if let Some(index) = operation { write!(f, "operation {} (operations[{index}]): ", index + 1)?; }
                write!(f, "{source}")
            }
            DbError::Invalid(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for DbError {}

impl DbError {
    pub fn is_busy(&self) -> bool {
        match self {
            Self::Sql { source, .. } | Self::Open { source, .. } => matches!(
                source.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
            ),
            _ => false,
        }
    }
}

fn sql(op: &'static str) -> impl FnOnce(rusqlite::Error) -> DbError {
    move |source| DbError::Sql { op, source }
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// A recently saved write. When several revisions arrive together, the
/// transaction's target distinguishes their authors' locations.
pub struct AgentEdit {
    pub author: String,
    pub at_ms: i64,
    pub layer: Option<String>,
}

/// A saved edit as its writer sent it, and whether that writer is an agent.
pub struct LoggedEdit {
    pub chat: Option<String>,
    pub agent: bool,
    pub transaction: sheet_model::Transaction,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DesignSummary {
    pub id: String,
    pub name: String,
    pub revision: i64,
    pub archived_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub node_count: usize,
}

/// A design's identity and revision, for change detection without its document.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignHead {
    pub id: String,
    pub name: String,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug)]
pub struct DesignRecord {
    pub summary: DesignSummary,
    pub document: Document,
}

/// A unique local match with its document, or the active listing to choose from.
#[derive(Debug)]
pub enum DesignLookup {
    Unique(DesignSummary, Arc<Document>),
    List(Vec<DesignHead>),
}

pub use comments::Comment;
pub use pairing::PairedBrowser;

/// What a stored-document transaction did.
#[derive(Debug)]
pub enum Applied {
    Applied { revision: i64, changed: Vec<String>, document: Arc<Document>, inverse: sheet_model::Transaction },
    /// The design moved past the expected revision; nothing was written.
    Stale { revision: i64 },
    /// The same transaction id already landed; nothing was written again.
    Duplicate { revision: i64 },
}

pub struct Receipt<'a> {
    pub fingerprint: &'a [u8; 32],
    pub result: &'a serde_json::Value,
}

fn reused_key() -> DbError {
    DbError::Invalid("Idempotency conflict: this key already committed a different request on this target. Nothing was changed. Re-read and use a fresh key for a new edit.".into())
}

/// A new asset with its ID allocated before the import writes its canvas transaction.
/// The importer can reference it in layers, then save the rows and layers together.
/// Which uploads an asset listing shows.
#[derive(Clone, Copy, Debug)]
pub enum AssetScope<'a> {
    /// This design's uploads plus legacy uploads that no design claims.
    Design(&'a str),
    /// Every upload in the library.
    All,
}

fn upload_digest(fields: &[&[u8]]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for field in fields {
        hash.update((field.len() as u64).to_be_bytes());
        hash.update(field);
    }
    hash.finalize().into()
}

// Project files can restore a deleted design under its original ID. Keep only
// a digest of the key and scope when the receipt cascades away with the design.
fn migrate_upload_guards(conn: &Connection) -> Result<(), DbError> {
    let installed = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='asset_upload_guard')",
        [], |row| row.get::<_, bool>(0),
    ).map_err(sql("check upload guards"))?;
    if installed { return Ok(()); }
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)
        .map_err(sql("begin upload guard migration"))?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS asset_upload_guard (token BLOB PRIMARY KEY) WITHOUT ROWID;")
        .map_err(sql("create upload guards"))?;
    backfill_upload_guards(&tx, None)?;
    tx.commit().map_err(sql("commit upload guards"))
}

fn backfill_upload_guards(conn: &Connection, design: Option<&str>) -> Result<(), DbError> {
    let query = match design {
        Some(_) => "SELECT user_id, design_id, retry_key FROM asset_upload_receipt WHERE design_id = ?1 AND user_id = ?2",
        None => "SELECT user_id, design_id, retry_key FROM asset_upload_receipt",
    };
    let mut receipts = conn.prepare(query).map_err(sql("read existing upload keys"))?;
    let mut save = conn.prepare("INSERT OR IGNORE INTO asset_upload_guard (token) VALUES (?1)")
        .map_err(sql("prepare upload guards"))?;
    let mut rows = match design {
        Some(id) => receipts.query([id, LOCAL_USER]),
        None => receipts.query([]),
    }.map_err(sql("list upload keys"))?;
    while let Some(row) = rows.next().map_err(sql("read upload key"))? {
        let field = |i: usize| row.get::<_, String>(i).map_err(sql("read upload key field"));
        let token = upload_digest(&[field(0)?.as_bytes(), field(1)?.as_bytes(), field(2)?.as_bytes()]);
        save.execute([token.as_slice()]).map_err(sql("backfill upload guard"))?;
    }
    Ok(())
}

fn migrate_chat_turn(conn: &Connection) -> Result<(), DbError> {
    let has_turn = || conn
        .query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('chat_turn') WHERE name = 'turn')", [], |r| r.get::<_, bool>(0))
        .map_err(sql("check chat_turn schema"));
    if has_turn()? {
        return Ok(());
    }
    let write = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)
        .map_err(sql("begin chat_turn migration"))?;
    if !has_turn()? {
        conn.execute_batch("ALTER TABLE chat_turn ADD COLUMN turn TEXT NOT NULL DEFAULT '';")
            .map_err(sql("add chat_turn token"))?;
    }
    write.commit().map_err(sql("commit chat_turn migration"))
}

/// Adds `asset.design_id` once. Existing uploads move to the first design that references
/// them; unreferenced ones keep a null design and stay visible everywhere.
fn migrate_asset_scope(conn: &Connection) -> Result<(), DbError> {
    let has_scope = || conn
        .query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('asset') WHERE name = 'design_id')", [], |r| r.get::<_, bool>(0))
        .map_err(sql("check asset schema"));
    if has_scope()? {
        return Ok(());
    }
    let write = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)
        .map_err(sql("begin asset migration"))?;
    if !has_scope()? {
        conn.execute_batch(
            "ALTER TABLE asset ADD COLUMN design_id text;
             CREATE INDEX asset_design_idx ON asset (user_id, design_id, created_at);",
        ).map_err(sql("scope assets to designs"))?;
        let mut designs = conn.prepare(
            "SELECT id, user_id, canvas_document FROM design
             WHERE canvas_document IS NOT NULL ORDER BY created_at, id",
        ).map_err(sql("read designs for asset migration"))?;
        let mut owners = conn.prepare(
            "UPDATE asset SET design_id = ?1 WHERE user_id = ?2 AND id = ?3 AND design_id IS NULL",
        ).map_err(sql("prepare asset ownership"))?;
        let mut rows = designs.query([]).map_err(sql("read designs for asset migration"))?;
        while let Some(row) = rows.next().map_err(sql("read design for asset migration"))? {
            let raw: String = row.get(2).map_err(sql("read canvas document"))?;
            let Ok(doc) = Document::parse_for_inspection(raw) else { continue };
            let design: String = row.get(0).map_err(sql("read design ID"))?;
            let user: String = row.get(1).map_err(sql("read design owner"))?;
            for id in sheet_model::assets::references(&doc) {
                owners.execute(params![design, user, id]).map_err(sql("assign asset to design"))?;
            }
        }
    }
    write.commit().map_err(sql("commit asset migration"))
}


pub struct ImportAsset<'a> {
    id: String,
    name: String,
    media_type: &'a str,
    bytes: &'a [u8],
}

impl<'a> ImportAsset<'a> {
    pub fn new(name: String, media_type: &'a str, bytes: &'a [u8]) -> Self {
        Self { id: sheet_model::new_id("asset"), name, media_type, bytes }
    }

    pub fn id(&self) -> &str { &self.id }
}

/// The design, page and selection open in the editor, for agents' `getSelection`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct EditorFocus {
    pub design_id: String,
    pub page_id: Option<String>,
    pub selection: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listing {
    Active,
    Archived,
}

pub struct Db {
    conn: Connection,
    asset_dir: Option<PathBuf>,
    shared: Arc<snapshots::Shared>,
    /// The last focus write owned by this connection, used for conditional release.
    focus_stamp: std::cell::Cell<Option<i64>>,
    // Owned by the library, so a busy writer cannot strand a scope when
    // the originating conversation or design tab has already closed.
    retiring_chats: std::cell::RefCell<std::collections::BTreeSet<String>>,
    outbox: remote::Outbox,
}

const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS `user` (`id` text PRIMARY KEY NOT NULL, `name` text NOT NULL, `email` text NOT NULL, `created_at` integer NOT NULL, `updated_at` integer NOT NULL);
CREATE TABLE IF NOT EXISTS `design` (`id` text NOT NULL, `user_id` text NOT NULL, `name` text NOT NULL, `shapes` text NOT NULL, `pages` text NOT NULL, `canvas_version` integer DEFAULT 1 NOT NULL, `canvas_document` text, `revision` integer DEFAULT 0 NOT NULL, `archived_at` integer, `created_at` integer NOT NULL, `updated_at` integer NOT NULL, PRIMARY KEY(`id`, `user_id`), FOREIGN KEY (`user_id`) REFERENCES `user`(`id`) ON UPDATE no action ON DELETE cascade);
CREATE INDEX IF NOT EXISTS `design_user_id_idx` ON `design` (`user_id`);
-- Revision and listing queries can stay on the index, off the large document rows.
CREATE INDEX IF NOT EXISTS design_head_idx ON design (user_id, id, revision, archived_at, updated_at, created_at, name);
-- Name resolution does not need to touch this index on every canvas revision.
CREATE INDEX IF NOT EXISTS design_active_name_idx ON design (user_id, name, id) WHERE archived_at IS NULL;
CREATE TABLE IF NOT EXISTS `canvas_transaction` (`design_id` text NOT NULL, `user_id` text NOT NULL, `author_user_id` text, `target_key` text NOT NULL, `transaction_id` text NOT NULL, `base_revision` integer NOT NULL, `revision` integer NOT NULL, `transaction` text NOT NULL, `created_at` integer NOT NULL, PRIMARY KEY(`user_id`, `design_id`, `target_key`, `transaction_id`), FOREIGN KEY (`design_id`,`user_id`) REFERENCES `design`(`id`,`user_id`) ON UPDATE no action ON DELETE cascade);
CREATE INDEX IF NOT EXISTS `canvas_transaction_target_revision_idx` ON `canvas_transaction` (`user_id`,`design_id`,`target_key`,`revision`);
CREATE TABLE IF NOT EXISTS canvas_receipt (
    user_id TEXT NOT NULL, design_id TEXT NOT NULL, target_key TEXT NOT NULL, transaction_id TEXT NOT NULL,
    fingerprint BLOB NOT NULL, result TEXT NOT NULL,
    PRIMARY KEY (user_id, design_id, target_key, transaction_id),
    FOREIGN KEY (user_id, design_id, target_key, transaction_id)
        REFERENCES canvas_transaction (user_id, design_id, target_key, transaction_id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS `asset` (`id` text PRIMARY KEY NOT NULL, `user_id` text NOT NULL, `name` text NOT NULL, `media_type` text NOT NULL, `size` integer NOT NULL, `storage_key` text, `data` text, `created_at` integer NOT NULL, FOREIGN KEY (`user_id`) REFERENCES `user`(`id`) ON UPDATE no action ON DELETE cascade);
-- Keep the receipt after asset removal so a delayed retry cannot recreate it.
CREATE TABLE IF NOT EXISTS asset_upload_receipt (
    design_id TEXT NOT NULL, user_id TEXT NOT NULL, retry_key TEXT NOT NULL,
    asset_id TEXT NOT NULL, fingerprint BLOB NOT NULL,
    PRIMARY KEY (design_id, user_id, retry_key),
    FOREIGN KEY (design_id, user_id) REFERENCES design (id, user_id) ON DELETE CASCADE
);
-- The asset list orders by created_at. Layout and thumbnail validity require
-- an exact change counter, including same-sized replacements by other processes.
CREATE TABLE IF NOT EXISTS asset_clock (id INTEGER PRIMARY KEY CHECK (id = 1), stamp INTEGER NOT NULL);
INSERT OR IGNORE INTO asset_clock (id, stamp) VALUES (1, 0);
CREATE TRIGGER IF NOT EXISTS asset_added AFTER INSERT ON asset BEGIN UPDATE asset_clock SET stamp = stamp + 1; END;
CREATE TRIGGER IF NOT EXISTS asset_changed AFTER UPDATE ON asset BEGIN UPDATE asset_clock SET stamp = stamp + 1; END;
CREATE TRIGGER IF NOT EXISTS asset_removed AFTER DELETE ON asset BEGIN UPDATE asset_clock SET stamp = stamp + 1; END;
-- A project's files can replace an asset under the same id, size, timestamp and rowid.
-- Leave existing rows alone until their first change. Never reuse a generation after deletion.
CREATE TABLE IF NOT EXISTS asset_version (
    generation INTEGER PRIMARY KEY AUTOINCREMENT,
    asset_id TEXT NOT NULL UNIQUE REFERENCES asset(id) ON UPDATE CASCADE ON DELETE CASCADE
);
CREATE TRIGGER IF NOT EXISTS version_new_asset AFTER INSERT ON asset BEGIN
    INSERT INTO asset_version (asset_id) VALUES (NEW.id);
END;
CREATE TRIGGER IF NOT EXISTS version_changed_asset AFTER UPDATE OF data, storage_key, media_type, size ON asset BEGIN
    DELETE FROM asset_version WHERE asset_id = NEW.id;
    INSERT INTO asset_version (asset_id) VALUES (NEW.id);
END;
CREATE INDEX IF NOT EXISTS `asset_stamp_idx` ON `asset` (`user_id`,`created_at`,`size`);
CREATE TABLE IF NOT EXISTS `user_preferences` (`user_id` text PRIMARY KEY NOT NULL, `shortcuts` text NOT NULL, `updated_at` integer NOT NULL, FOREIGN KEY (`user_id`) REFERENCES `user`(`id`) ON UPDATE no action ON DELETE cascade);
CREATE TABLE IF NOT EXISTS `design_comment` (`id` text NOT NULL, `design_id` text NOT NULL, `user_id` text NOT NULL, `node_id` text NOT NULL, `node_label` text NOT NULL, `body` text NOT NULL, `author` text DEFAULT 'user' NOT NULL, `resolved_at` integer, `created_at` integer NOT NULL, `updated_at` integer NOT NULL, PRIMARY KEY(`id`, `user_id`), FOREIGN KEY (`design_id`,`user_id`) REFERENCES `design`(`id`,`user_id`) ON UPDATE no action ON DELETE cascade);
CREATE TABLE IF NOT EXISTS `design_layer_state` (`design_id` text NOT NULL, `user_id` text NOT NULL, `collapsed` text NOT NULL, `updated_at` integer NOT NULL, PRIMARY KEY(`design_id`, `user_id`), FOREIGN KEY (`design_id`,`user_id`) REFERENCES `design`(`id`,`user_id`) ON UPDATE no action ON DELETE cascade);
CREATE TABLE IF NOT EXISTS `design_view_state` (`design_id` text NOT NULL, `user_id` text NOT NULL, `page_key` text NOT NULL, `pan_x` real NOT NULL, `pan_y` real NOT NULL, `zoom` real NOT NULL, `updated_at` integer NOT NULL, PRIMARY KEY(`design_id`, `user_id`, `page_key`), FOREIGN KEY (`design_id`,`user_id`) REFERENCES `design`(`id`,`user_id`) ON UPDATE no action ON DELETE cascade);
CREATE TABLE IF NOT EXISTS design_guides (
    design_id TEXT NOT NULL, user_id TEXT NOT NULL, page_key TEXT NOT NULL, guides TEXT NOT NULL,
    PRIMARY KEY (design_id, user_id, page_key),
    FOREIGN KEY (design_id, user_id) REFERENCES design(id, user_id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS design_frame_grids (
    design_id TEXT NOT NULL, user_id TEXT NOT NULL, frame_id TEXT NOT NULL, grids TEXT NOT NULL,
    PRIMARY KEY (design_id, user_id, frame_id),
    FOREIGN KEY (design_id, user_id) REFERENCES design(id, user_id) ON DELETE CASCADE
);
-- Edits from a shared page that have no other record, so one sent twice applies once.
CREATE TABLE IF NOT EXISTS guest_edit (
    design_id TEXT NOT NULL, user_id TEXT NOT NULL, edit_id TEXT NOT NULL, created_at INTEGER NOT NULL,
    PRIMARY KEY (design_id, user_id, edit_id),
    FOREIGN KEY (design_id, user_id) REFERENCES design(id, user_id) ON DELETE CASCADE
);
-- Picture addresses and paths guests put in designs. They must not reach this computer's files or network.
CREATE TABLE IF NOT EXISTS guest_source (src TEXT PRIMARY KEY NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS `editor_focus` (`user_id` text PRIMARY KEY NOT NULL, `design_id` text NOT NULL, `draft_id` text, `page_id` text, `selection` text NOT NULL, `updated_at` integer NOT NULL);
CREATE TABLE IF NOT EXISTS chat_turn (
    chat TEXT PRIMARY KEY, design_id TEXT NOT NULL, page TEXT, selection TEXT NOT NULL, started INTEGER NOT NULL,
    turn TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS editor_session (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES editor_focus(user_id) ON DELETE CASCADE,
    stamp INTEGER NOT NULL, pid INTEGER NOT NULL, started INTEGER NOT NULL
);
"#;

/// The app and standalone server share a library within each build profile.
/// Explicit paths still take precedence, including for headless runs.
pub fn default_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("SHEET_DATA_DIR") {
        return PathBuf::from(dir).join("sheet.db");
    }
    if let Some(p) = std::env::var_os("SHEET_SQLITE_PATH") {
        return PathBuf::from(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let root = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or(home)
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"))
    };
    library_path(&root, cfg!(debug_assertions))
}

fn library_path(root: &Path, dev: bool) -> PathBuf {
    // Assets, settings and thumbnails live beside the database.
    let folder = match (cfg!(any(target_os = "macos", target_os = "windows")), dev) {
        (true, false) => "Sheet",
        (true, true) => "Sheet Dev",
        (false, false) => "sheet",
        (false, true) => "sheet-dev",
    };
    root.join(folder).join("sheet.db")
}

impl Db {
    pub fn open(path: &Path) -> Result<Db, DbError> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path).map_err(|source| DbError::Open { path: path.into(), source })?;
        let dir = (path != Path::new(":memory:")).then(|| path.with_file_name("assets"));
        Db::init(conn, dir)
    }

    pub fn in_memory() -> Result<Db, DbError> {
        Db::init(Connection::open_in_memory().map_err(sql("open in-memory database"))?, None)
    }

    fn existing_connection(path: &Path) -> Result<Connection, DbError> {
        Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|source| DbError::Open { path: path.into(), source })
    }

    /// Initialize and migrate a configured library, without creating a replacement if it moved.
    pub fn open_existing(path: &Path) -> Result<Db, DbError> {
        Self::init(Self::existing_connection(path)?, Some(path.with_file_name("assets")))
    }

    /// An additional connection to a database already initialized by this server.
    /// Never create a new file or run schema migrations on a request worker.
    pub fn open_worker(path: &Path) -> Result<Db, DbError> {
        let conn = Self::existing_connection(path)?;
        if conn.path().is_none_or(str::is_empty) {
            return Err(DbError::Invalid("A worker needs the path of an initialized database file.".into()));
        }
        Self::configure(&conn)?;
        let shared = snapshots::Shared::for_file(conn.path());
        Ok(Db { conn, asset_dir: Some(path.with_file_name("assets")), shared, focus_stamp: Default::default(), retiring_chats: Default::default(), outbox: Default::default() })
    }

    fn configure(conn: &Connection) -> Result<(), DbError> {
        conn.busy_timeout(BUSY_TIMEOUT).map_err(sql("set busy timeout"))?;
        // In WAL mode NORMAL skips the fsync on every commit (checkpoints still sync), so
        // agents' many small writes stay fast. A crash cannot corrupt the file; at worst a
        // power loss drops the last commits.
        conn.pragma_update(None, "synchronous", "NORMAL").map_err(sql("set synchronous"))?;
        conn.pragma_update(None, "foreign_keys", "ON").map_err(sql("enable foreign keys"))?;
        conn.pragma_update(None, "temp_store", "MEMORY").map_err(sql("set temp_store"))?;
        conn.pragma_update(None, "cache_size", -2000).map_err(sql("set cache_size"))?;
        Ok(())
    }

    fn init(conn: Connection, asset_dir: Option<PathBuf>) -> Result<Db, DbError> {
        conn.pragma_update(None, "journal_mode", "WAL").map_err(sql("enable WAL"))?;
        Self::configure(&conn)?;
        conn.execute_batch(SCHEMA).map_err(sql("create schema"))?;
        conn.execute_batch(pairing::SCHEMA).map_err(sql("create pairing schema"))?;
        conn.execute_batch(repository::projects::SCHEMA).map_err(sql("create project schema"))?;
        comments::migrate(&conn)?;
        migrate_asset_scope(&conn)?;
        migrate_chat_turn(&conn)?;
        migrate_upload_guards(&conn)?;
        let now = now_ms();
        conn.execute(
            "INSERT OR IGNORE INTO user (id, name, email, created_at, updated_at) VALUES (?1, 'Local', 'local@sheet.local', ?2, ?2)",
            params![LOCAL_USER, now],
        )
        .map_err(sql("create the local user"))?;
        drafts::migrate(&conn)?;
        let shared = snapshots::Shared::for_file(conn.path());
        Ok(Db { conn, asset_dir, shared, focus_stamp: Default::default(), retiring_chats: Default::default(), outbox: Default::default() })
    }

    pub fn list(&self, listing: Listing) -> Result<Vec<DesignSummary>, DbError> {
        let filter = match listing {
            Listing::Active => "archived_at IS NULL",
            Listing::Archived => "archived_at IS NOT NULL",
        };
        // Counting `"kind":` is close enough for a card's subtitle. SQLite counts it (each one
        // removed shortens the text by 7 characters), so no document is copied out to count.
        let q = format!(
            "SELECT id, name, revision, archived_at, created_at, updated_at, \
             COALESCE((length(canvas_document) - length(replace(canvas_document, '\"kind\":', ''))) / 7, 0) \
             FROM design WHERE user_id = ?1 AND {filter} ORDER BY updated_at DESC"
        );
        let mut stmt = self.conn.prepare_cached(&q).map_err(sql("list designs"))?;
        let rows = stmt
            .query_map(params![LOCAL_USER], |r| {
                let count: i64 = r.get(6)?;
                Ok(DesignSummary {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    revision: r.get(2)?,
                    archived_at: r.get(3)?,
                    created_at: r.get(4)?,
                    updated_at: r.get(5)?,
                    node_count: usize::try_from(count).unwrap_or(0),
                })
            })
            .map_err(sql("list designs"))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(sql("read design rows"))
    }

    /// What [`Db::list`] returns, minus the documents: cheap enough for the file list to poll.
    pub fn design_heads(&self, listing: Listing) -> Result<Vec<DesignHead>, DbError> {
        if listing == Listing::Active && let Some(listed) = self.outbox.listed() { return Ok(listed); }
        let filter = match listing {
            Listing::Active => "archived_at IS NULL",
            Listing::Archived => "archived_at IS NOT NULL",
        };
        let q = format!("SELECT id, name, revision, created_at, updated_at
            FROM design INDEXED BY design_head_idx WHERE user_id = ?1 AND {filter} ORDER BY updated_at DESC");
        self.read_heads(&q, params![LOCAL_USER])
    }

    /// Exact, case-sensitive matches only. Avoid materializing every unrelated
    /// design or its document for a name lookup in a large library.
    pub fn active_heads_named(&self, name: &str) -> Result<Vec<DesignHead>, DbError> {
        if let Some(mut rows) = self.outbox.listed() {
            rows.retain(|d| d.name == name);
            return Ok(rows);
        }
        // Find IDs by name, then read the current revision from the covering
        // index. The large document rows stay out of both lookups.
        self.read_heads("SELECT h.id, h.name, h.revision, h.created_at, h.updated_at
            FROM design AS d INDEXED BY design_active_name_idx
            CROSS JOIN design AS h INDEXED BY design_head_idx ON h.user_id = d.user_id AND h.id = d.id
            WHERE d.user_id = ?1 AND d.name = ?2 AND d.archived_at IS NULL ORDER BY h.updated_at DESC",
            params![LOCAL_USER, name])
    }

    fn read_heads(&self, query: &str, bindings: impl rusqlite::Params) -> Result<Vec<DesignHead>, DbError> {
        let mut stmt = self.conn.prepare_cached(query).map_err(sql("list design heads"))?;
        let rows = stmt
            .query_map(bindings, |r| Ok(DesignHead { id: r.get(0)?, name: r.get(1)?, revision: r.get(2)?, created_at: r.get(3)?, updated_at: r.get(4)? }))
            .map_err(sql("list design heads"))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(sql("read design heads"))
    }

    /// The id, name and revision of the active designs among `ids`. The work grows
    /// with the ids asked for, not with the library.
    pub fn active_names<'a>(&self, ids: impl IntoIterator<Item = &'a str>) -> Result<Vec<(String, String, i64)>, DbError> {
        let ids = serde_json::Value::from_iter(ids).to_string();
        let mut stmt = self.conn.prepare_cached("SELECT d.id, d.name, d.revision FROM json_each(?1) AS wanted
            CROSS JOIN design AS d INDEXED BY design_head_idx ON d.user_id = ?2 AND d.id = wanted.value
            WHERE d.archived_at IS NULL").map_err(sql("look up open designs"))?;
        let rows = stmt.query_map(params![ids, LOCAL_USER], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql("look up open designs"))?;
        rows.collect::<Result<_, _>>().map_err(sql("read open designs"))
    }

    /// Resolve the name and load the document in one SQLite snapshot. A rename or
    /// archive can change which design matches without advancing its revision.
    pub fn lookup_design(&self, name: &str) -> Result<DesignLookup, DbError> {
        // A web editor's remote listing and its local copy have no shared snapshot.
        if let Some(list) = self.outbox.listed() { return Ok(DesignLookup::List(list)); }
        let tx = self.conn.unchecked_transaction().map_err(sql("begin design lookup"))?;
        let matches = self.active_heads_named(name)?;
        let lookup = match matches.as_slice() {
            [head] => {
                let (summary, document) = self.current_design(&head.id)?;
                DesignLookup::Unique(summary, document)
            }
            _ => DesignLookup::List(self.design_heads(Listing::Active)?),
        };
        tx.commit().map_err(sql("finish design lookup"))?;
        Ok(lookup)
    }

    /// SQLite's per-connection data version: increments when any other connection commits.
    pub fn data_version(&self) -> i64 {
        self.conn
            .prepare_cached("PRAGMA data_version")
            .and_then(|mut stmt| stmt.query_row([], |r| r.get(0)))
            .unwrap_or(0)
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub fn try_writer_barrier(&self) -> Result<(), DbError> {
        self.try_write(|| {
            let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate)
                .map_err(sql("check for an unfinished database write"))?;
            tx.rollback().map_err(sql("release the database writer"))
        })
    }

    /// Revisions across both listings, without loading canvas documents.
    pub fn design_revisions(&self) -> Result<std::collections::HashMap<String, i64>, DbError> {
        if let Some(listed) = self.outbox.listed() { return Ok(listed.into_iter().map(|h| (h.id, h.revision)).collect()); }
        let mut stmt = self.conn.prepare_cached("SELECT id, revision FROM design WHERE user_id = ?1").map_err(sql("list design revisions"))?;
        let rows = stmt.query_map(params![LOCAL_USER], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql("list design revisions"))?;
        rows.collect::<Result<_, _>>().map_err(sql("read design revisions"))
    }

    /// Read the row metadata even on a hit: renaming and archiving do not bump the revision.
    pub fn current_design(&self, id: &str) -> Result<(DesignSummary, Arc<Document>), DbError> {
        let cached = self.shared.latest(id);
        let candidate = cached.as_ref().map(|(rev, _)| *rev);
        let (summary, doc) = self.read_design(id, cached, Document::parse)?;
        let doc = if candidate == Some(summary.revision) { doc } else {
            self.shared.remember(id, summary.revision, doc)
        };
        Ok((summary, doc))
    }

    pub fn inspect_design(&self, id: &str) -> Result<(DesignSummary, Arc<Document>), DbError> {
        match self.current_design(id) {
            Err(DbError::Document { source: sheet_model::ParseError::TooDeep, .. }) => {
                self.read_design(id, None, Document::parse_for_inspection)
            }
            result => result,
        }
    }

    pub fn design_for_transaction(&self, id: &str, tx: &sheet_model::Transaction) -> Result<(DesignSummary, Arc<Document>), DbError> {
        if !tx.operations.is_empty() && tx.operations.iter().all(|op| matches!(op, sheet_model::Operation::NodeMove { .. })) {
            self.inspect_design(id)
        } else {
            self.current_design(id)
        }
    }

    pub fn design_name(&self, id: &str) -> Result<String, DbError> {
        self.design_version(id).map(|(_, name)| name)
    }

    /// Renames do not advance the revision. Check the pair in one SQLite
    /// snapshot, without reading the canvas or evicting a cached document.
    pub fn design_version(&self, id: &str) -> Result<(i64, String), DbError> {
        self.conn.prepare_cached("SELECT revision, name FROM design INDEXED BY design_head_idx WHERE id = ?1 AND user_id = ?2")
            .and_then(|mut stmt| stmt.query_row(params![id, LOCAL_USER], |r| Ok((r.get(0)?, r.get(1)?))).optional())
            .map_err(sql("read design name"))?.ok_or_else(|| DbError::NotFound { design: id.into() })
    }

    pub fn get(&self, id: &str) -> Result<DesignRecord, DbError> {
        let (summary, doc) = self.read_design(id, None, Document::parse)?;
        Ok(DesignRecord { summary, document: Arc::unwrap_or_clone(doc) })
    }

    /// Check the candidate and read the row in one SQLite snapshot. CASE keeps
    /// SQLite from materializing the canvas JSON on a hit, even on large designs.
    fn read_design(&self, id: &str, cached: Option<(i64, Arc<Document>)>, parse: fn(String) -> Result<Document, sheet_model::ParseError>) -> Result<(DesignSummary, Arc<Document>), DbError> {
        let candidate = cached.as_ref().map(|(rev, _)| *rev);
        let row = self.conn.prepare_cached(
            "SELECT name, revision, archived_at, created_at, updated_at,
             CASE WHEN revision = ?3 THEN NULL ELSE
                 (SELECT canvas_document FROM design WHERE id = ?1 AND user_id = ?2) END
             FROM design INDEXED BY design_head_idx WHERE id = ?1 AND user_id = ?2",
        ).and_then(|mut stmt| stmt.query_row(params![id, LOCAL_USER, candidate], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get::<_, Option<String>>(5)?))
        }).optional()).map_err(sql("read design"))?;
        let Some((name, revision, archived_at, created_at, updated_at, json)) = row else {
            return Err(DbError::NotFound { design: id.into() });
        };
        let mut document = match cached {
            Some((rev, doc)) if rev == revision => doc,
            _ => {
                let json = json.ok_or_else(|| DbError::NoDocument { design: id.into() })?;
                Arc::new(parse(json).map_err(|source| DbError::Document { design: id.into(), source })?)
            }
        };
        // Renaming is metadata-only and does not advance the canvas revision.
        if document.name != name {
            Arc::make_mut(&mut document).name.clone_from(&name);
        }
        let summary = DesignSummary {
            id: id.into(), name, revision, archived_at, created_at, updated_at, node_count: document.node_count(),
        };
        Ok((summary, document))
    }

    pub fn create(&self, name: &str) -> Result<DesignSummary, DbError> {
        self.create_as(sheet_model::new_id("design"), name)
    }

    /// Makes a design whose id was chosen where it was asked for.
    pub fn create_as(&self, id: String, name: &str) -> Result<DesignSummary, DbError> {
        let now = now_ms();
        let doc = Document::empty(id.clone(), name, now as f64);
        self.conn
            .execute(
                "INSERT INTO design (id, user_id, name, shapes, pages, canvas_version, canvas_document, revision, created_at, updated_at) VALUES (?1, ?2, ?3, '[]', '[]', 3, ?4, 0, ?5, ?5)",
                params![id, LOCAL_USER, name, doc.to_json(), now],
            )
            .map_err(sql("create design"))?;
        self.signal_if_committed();
        Ok(DesignSummary { id, name: name.into(), revision: 0, archived_at: None, created_at: now, updated_at: now, node_count: 0 })
    }

    /// Saves `doc` if the stored revision is still `expected`; returns the new revision.
    pub fn save(&self, id: &str, doc: &Document, expected: i64) -> Result<i64, DbError> {
        // A direct save must never persist more nodes than a cold open accepts.
        if doc.node_count() > sheet_model::MAX_NODES {
            return Err(DbError::Apply { design: id.into(), operation: None, source: sheet_model::ApplyError::TooManyNodes });
        }
        let now = now_ms();
        let changed = self
            .conn
            .prepare_cached(
                "UPDATE design SET canvas_document = ?1, canvas_version = 3, revision = revision + 1, updated_at = ?2 WHERE id = ?3 AND user_id = ?4 AND revision = ?5",
            )
            .and_then(|mut stmt| stmt.execute(params![doc.to_json(), now, id, LOCAL_USER, expected]))
            .map_err(sql("save design"))?;
        if changed == 1 {
            self.signal_if_committed();
            return Ok(expected + 1);
        }
        let actual: Option<i64> = self
            .conn
            .prepare_cached("SELECT revision FROM design WHERE id = ?1 AND user_id = ?2")
            .and_then(|mut stmt| stmt.query_row(params![id, LOCAL_USER], |r| r.get(0)).optional())
            .map_err(sql("read revision"))?;
        match actual {
            None => Err(DbError::NotFound { design: id.into() }),
            Some(actual) => Err(DbError::Conflict { design: id.into(), expected, actual }),
        }
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<(), DbError> {
        let n = self
            .conn
            .execute("UPDATE design SET name = ?1, updated_at = ?2 WHERE id = ?3 AND user_id = ?4", params![name, now_ms(), id, LOCAL_USER])
            .map_err(sql("rename design"))?;
        if n == 0 {
            return Err(DbError::NotFound { design: id.into() });
        }
        self.release_snapshots(id);
        self.signal_if_committed();
        self.outbox.push(id, || Outgoing::new(Edit::Rename { name: name.into() }, Vec::new()));
        Ok(())
    }

    pub fn set_archived(&self, id: &str, archived: bool) -> Result<(), DbError> {
        let at = archived.then(now_ms);
        let n = self
            .conn
            .execute("UPDATE design SET archived_at = ?1 WHERE id = ?2 AND user_id = ?3", params![at, id, LOCAL_USER])
            .map_err(sql("archive design"))?;
        if n == 0 {
            return Err(DbError::NotFound { design: id.into() });
        }
        self.signal_if_committed();
        Ok(())
    }

    /// Only a pristine scratch file may leave the active list on tab close. Check
    /// the store in the same statement as the write: a parked tab can be stale.
    pub fn archive_untouched(&self, id: &str) -> Result<bool, DbError> {
        self.archive_untouched_named(id, "Untitled")
    }

    /// A failed import can start with a file name. Match the name supplied at
    /// creation so a concurrent rename protects it even within the same millisecond.
    pub fn archive_untouched_named(&self, id: &str, original_name: &str) -> Result<bool, DbError> {
        let changed = self.conn.execute(
            "UPDATE design SET archived_at = ?3
             WHERE id = ?1 AND user_id = ?2 AND archived_at IS NULL AND revision = 0
               AND name = ?4 AND created_at = updated_at
               AND NOT EXISTS (SELECT 1 FROM design_comment WHERE design_id = ?1 AND user_id = ?2)
               AND NOT EXISTS (SELECT 1 FROM comment_thread WHERE design_id = ?1 AND user_id = ?2)
               AND NOT EXISTS (SELECT 1 FROM asset WHERE design_id = ?1 AND user_id = ?2)
               AND NOT EXISTS (SELECT 1 FROM canvas_transaction WHERE design_id = ?1 AND user_id = ?2)",
            params![id, LOCAL_USER, now_ms(), original_name],
        ).map_err(sql("archive an untouched design"))?;
        if changed > 0 {
            self.signal_if_committed();
        }
        Ok(changed > 0)
    }

    /// Called only after explicit confirmation. Keep the store's archive guard
    /// inside the same transaction so a failed delete leaves the design visible.
    pub fn delete_confirmed(&self, id: &str) -> Result<(), DbError> {
        let write = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate)
            .map_err(sql("start design deletion"))?;
        self.set_archived(id, true)?;
        self.delete(id)?;
        write.commit().map_err(sql("commit design deletion"))?;
        self.signal_if_committed();
        Ok(())
    }

    /// The only hard delete, and only for an archived design.
    pub fn delete(&self, id: &str) -> Result<(), DbError> {
        let write = self.write("begin design deletion")?;
        let archived: Option<Option<i64>> = self
            .conn
            .query_row("SELECT archived_at FROM design WHERE id = ?1 AND user_id = ?2", params![id, LOCAL_USER], |r| r.get(0))
            .optional()
            .map_err(sql("read design"))?;
        match archived {
            None => Err(DbError::NotFound { design: id.into() }),
            Some(None) => Err(DbError::NotArchived { design: id.into() }),
            Some(Some(_)) => {
                // A previous server version may have added receipts after migration.
                // Protect them before the foreign key cascade removes them.
                backfill_upload_guards(&self.conn, Some(id))?;
                self.conn.execute("DELETE FROM design WHERE id = ?1 AND user_id = ?2", params![id, LOCAL_USER]).map_err(sql("delete design"))?;
                self.commit(write, "commit design deletion")?;
                self.release_snapshots(id);
                self.signal_if_committed();
                Ok(())
            }
        }
    }

    pub fn duplicate(&self, id: &str) -> Result<DesignSummary, DbError> {
        let rec = self.get(id)?;
        let copy = self.create(&format!("{} copy", rec.summary.name))?;
        let mut doc = rec.document;
        doc.id = copy.id.clone();
        doc.name = copy.name.clone();
        self.save(&copy.id, &doc, 0)?;
        if let Some(files) = self.design_files(id)? {
            self.link_project(&copy.id, &files.root)?;
        }
        Ok(DesignSummary { revision: 1, node_count: doc.node_count(), ..copy })
    }

    /// The layers folded shut in the editor's layers panel for `design`; empty when none were saved.
    pub fn collapsed_layers(&self, design: &str) -> Result<Vec<String>, DbError> {
        Ok(self.saved_collapsed_layers(design)?.unwrap_or_default())
    }

    pub fn saved_collapsed_layers(&self, design: &str) -> Result<Option<Vec<String>>, DbError> {
        let json: Option<String> = self
            .conn
            .query_row("SELECT collapsed FROM design_layer_state WHERE design_id = ?1 AND user_id = ?2", params![design, LOCAL_USER], |r| r.get(0))
            .optional()
            .map_err(sql("read collapsed layers"))?;
        // A row that no longer parses is treated as nothing folded; the next save rewrites it.
        Ok(json.map(|j| serde_json::from_str(&j).unwrap_or_default()))
    }

    /// Remembers which layers are folded shut for `design`, replacing what was saved before.
    pub fn set_collapsed_layers(&self, design: &str, ids: &[String]) -> Result<(), DbError> {
        let json = serde_json::to_string(ids).map_err(|e| DbError::Invalid(format!("The folded layers could not be encoded ({e}); the layers panel keeps them until the design closes.")))?;
        self.conn
            .execute(
                "INSERT INTO design_layer_state (design_id, user_id, collapsed, updated_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(design_id, user_id) DO UPDATE SET collapsed = excluded.collapsed, updated_at = excluded.updated_at",
                params![design, LOCAL_USER, json, now_ms()],
            )
            .map_err(sql("save collapsed layers"))?;
        Ok(())
    }

    /// The camera (pan and zoom) last used on each page of `design`. Page 1, which has no node,
    /// is `None`. Rows with a zoom that is not a positive number are skipped.
    pub fn page_cameras(&self, design: &str) -> Result<Vec<(Option<String>, [f32; 2], f32)>, DbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT page_key, pan_x, pan_y, zoom FROM design_view_state WHERE design_id = ?1 AND user_id = ?2")
            .map_err(sql("read page cameras"))?;
        let rows = stmt
            .query_map(params![design, LOCAL_USER], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?)))
            .map_err(sql("read page cameras"))?;
        let mut out = Vec::new();
        for row in rows {
            let (key, x, y, zoom) = row.map_err(sql("read page cameras"))?;
            if !(zoom.is_finite() && zoom > 0.0 && x.is_finite() && y.is_finite()) {
                continue;
            }
            let page = (key != PAGE_ONE_KEY).then_some(key);
            out.push((page, [x as f32, y as f32], zoom as f32));
        }
        Ok(out)
    }

    pub fn set_page_cameras(&self, design: &str, cameras: &std::collections::HashMap<Option<String>, ([f32; 2], f32)>) -> Result<(), DbError> {
        let tx = self.conn.unchecked_transaction().map_err(sql("begin saving page cameras"))?;
        for (page, (pan, zoom)) in cameras {
            self.set_page_camera(design, page.as_deref(), *pan, *zoom)?;
        }
        tx.commit().map_err(sql("save page cameras"))
    }

    /// Remembers the camera on one page of `design`, replacing the one saved before.
    pub fn set_page_camera(&self, design: &str, page: Option<&str>, pan: [f32; 2], zoom: f32) -> Result<(), DbError> {
        if !(zoom.is_finite() && zoom > 0.0 && pan[0].is_finite() && pan[1].is_finite()) {
            return Err(DbError::Invalid(format!("The camera (pan {pan:?}, zoom {zoom}) is not a real position, so it was not remembered. The design itself is unchanged.")));
        }
        self.conn
            .execute(
                "INSERT INTO design_view_state (design_id, user_id, page_key, pan_x, pan_y, zoom, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT(design_id, user_id, page_key) DO UPDATE SET pan_x = excluded.pan_x, pan_y = excluded.pan_y, zoom = excluded.zoom, updated_at = excluded.updated_at",
                params![design, LOCAL_USER, page.unwrap_or(PAGE_ONE_KEY), f64::from(pan[0]), f64::from(pan[1]), f64::from(zoom), now_ms()],
            )
            .map_err(sql("save page camera"))?;
        Ok(())
    }

    /// Tells agents what the person has selected: the open design, its page, and
    /// the selected node ids. One row; the latest editor to write wins.
    pub fn set_editor_focus(&self, focus: &EditorFocus) -> Result<(), DbError> {
        let json = serde_json::to_string(&focus.selection).map_err(|e| DbError::Invalid(format!("The selection could not be encoded ({e}); agents keep the previous one.")))?;
        let tx = self.conn.unchecked_transaction().map_err(sql("begin publishing the editor selection"))?;
        let stamp = tx.query_row(
            "INSERT INTO editor_focus (user_id, design_id, page_id, selection, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(user_id) DO UPDATE SET
             design_id = excluded.design_id, draft_id = NULL, page_id = excluded.page_id,
             selection = excluded.selection, updated_at = max(excluded.updated_at, editor_focus.updated_at + 1)
             RETURNING updated_at",
            params![LOCAL_USER, focus.design_id, focus.page_id, json, now_ms()], |r| r.get(0),
        ).map_err(sql("save the editor selection"))?;
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Some(started) = Self::editor_session_start() {
            tx.execute(
                "INSERT OR REPLACE INTO editor_session (user_id, stamp, pid, started) VALUES (?1, ?2, ?3, ?4)",
                params![LOCAL_USER, stamp, std::process::id(), started],
            ).map_err(sql("save the editor session"))?;
        }
        tx.commit().map_err(sql("publish the editor selection"))?;
        self.focus_stamp.set(Some(stamp));
        Ok(())
    }

    pub fn clear_editor_focus(&self) -> Result<(), DbError> {
        let Some(stamp) = self.focus_stamp.get() else { return Ok(()) };
        self.conn.execute("DELETE FROM editor_focus WHERE user_id = ?1 AND updated_at = ?2", params![LOCAL_USER, stamp])
            .map_err(sql("clear the editor selection"))?;
        self.focus_stamp.set(None);
        Ok(())
    }

    /// Focus is transient. An editor frame must never sleep behind a write,
    /// including one by a standalone MCP process. The next poll retries with
    /// the latest selection. This connection is exclusively owned by the UI.
    pub fn try_set_editor_focus(&self, focus: &EditorFocus) -> Result<(), DbError> {
        self.try_write(|| self.set_editor_focus(focus))
    }

    pub fn try_clear_editor_focus(&self) -> Result<(), DbError> {
        if self.focus_stamp.get().is_none() {
            return Ok(());
        }
        self.try_write(|| self.clear_editor_focus())
    }

    /// Renew a live editor without reclaiming focus from a different window.
    pub fn refresh_editor_focus(&self) -> Result<(), DbError> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if Self::editor_session_start().is_some() { return Ok(()); }
        self.renew_editor_focus()
    }

    pub fn renew_editor_focus(&self) -> Result<(), DbError> {
        let Some(stamp) = self.focus_stamp.get() else { return Ok(()) };
        let now = now_ms();
        if now - stamp < 10_000 {
            return Ok(());
        }
        self.try_write(|| {
            let tx = self.conn.unchecked_transaction().map_err(sql("begin renewing the editor selection"))?;
            let updated = tx.execute(
                "UPDATE editor_focus SET updated_at = ?3 WHERE user_id = ?1 AND updated_at = ?2",
                params![LOCAL_USER, stamp, now],
            ).map_err(sql("renew the editor selection"))?;
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            if updated > 0 && Self::editor_session_start().is_some() {
                tx.execute(
                    "UPDATE editor_session SET stamp = ?3 WHERE user_id = ?1 AND stamp = ?2",
                    params![LOCAL_USER, stamp, now],
                ).map_err(sql("renew the editor session"))?;
            }
            tx.commit().map_err(sql("finish renewing the editor selection"))?;
            self.focus_stamp.set((updated > 0).then_some(now));
            Ok(())
        })
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub fn editor_session_start() -> Option<i64> {
        static START: std::sync::OnceLock<Option<i64>> = std::sync::OnceLock::new();
        *START.get_or_init(|| process_start(std::process::id() as i32))
    }

    fn try_write(&self, write: impl FnOnce() -> Result<(), DbError>) -> Result<(), DbError> {
        self.conn.busy_timeout(std::time::Duration::ZERO).map_err(sql("disable the database busy timeout"))?;
        let result = write();
        self.conn.busy_timeout(BUSY_TIMEOUT).map_err(sql("restore busy timeout"))?;
        result
    }

    /// Ignore abandoned sessions and targets that are no longer openable.
    pub fn editor_focus(&self) -> Result<Option<(EditorFocus, i64)>, DbError> {
        self.conn
            .query_row("SELECT f.design_id, f.page_id, f.selection, f.updated_at, s.pid, s.started
                FROM editor_focus f JOIN design d ON d.id = f.design_id AND d.user_id = f.user_id
                LEFT JOIN editor_session s ON s.user_id = f.user_id AND s.stamp = f.updated_at
                WHERE f.user_id = ?1 AND d.archived_at IS NULL",
                params![LOCAL_USER], |r| {
                    let at: i64 = r.get(3)?;
                    if at < now_ms() - 30_000 {
                        #[cfg(any(target_os = "macos", target_os = "linux"))]
                        let live = r.get::<_, Option<i32>>(4)?.zip(r.get::<_, Option<i64>>(5)?)
                            .is_some_and(|(pid, started)| process_start(pid) == Some(started));
                        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                        let live = false;
                        if !live { return Ok(None); }
                    }
                    let focus = EditorFocus {
                        design_id: r.get(0)?, page_id: r.get(1)?,
                        selection: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
                    };
                    Ok(Some((focus, at)))
                })
            .optional()
            .map(Option::flatten)
            .map_err(sql("read the editor selection"))
    }

    /// Applies `tx` to the stored document if it is still at `expected`, logging it for
    /// idempotency: a retry with the same transaction id reports the revision it made.
    pub fn apply(&self, design: &str, expected: i64, tx: &sheet_model::Transaction, author: &str) -> Result<Applied, DbError> {
        self.apply_canvas(design, expected, tx, author, None)
    }

    pub fn receipt(&self, design: &str, key: &str, fingerprint: &[u8; 32]) -> Result<Option<(i64, serde_json::Value)>, DbError> {
        let logged = self.conn.query_row(
            "SELECT t.revision, r.fingerprint, r.result FROM canvas_transaction t
             LEFT JOIN canvas_receipt r USING (user_id, design_id, target_key, transaction_id)
             WHERE t.user_id = ?1 AND t.design_id = ?2 AND t.target_key = ?3 AND t.transaction_id = ?4",
            params![LOCAL_USER, design, MAIN, key],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<Vec<u8>>>(1)?, r.get::<_, Option<String>>(2)?)),
        ).optional().map_err(sql("read edit receipt"))?;
        let Some((revision, previous, result)) = logged else { return Ok(None) };
        if previous.as_deref() != Some(fingerprint.as_slice()) { return Err(reused_key()); }
        let result = serde_json::from_str(&result.ok_or_else(reused_key)?).map_err(|_| DbError::Invalid("Unable to read the original receipt. Inspect the design before retrying.".into()))?;
        Ok(Some((revision, result)))
    }

    pub fn apply_canvas(&self, design: &str, expected: i64, tx: &sheet_model::Transaction, author: &str, receipt: Option<Receipt<'_>>) -> Result<Applied, DbError> {
        self.apply_with_guides(design, expected, tx, author, receipt, &[])
    }

    /// Keep a page promotion and its local ruler guides atomic. Only the document
    /// transaction travels to other editors or goes in the log.
    pub fn apply_with_guides(
        &self, design: &str, expected: i64, tx: &sheet_model::Transaction, author: &str,
        receipt: Option<Receipt<'_>>, pages: &[(sheet_model::PageId, Vec<guides::CanvasGuide>)],
    ) -> Result<Applied, DbError> {
        let writer = self.shared.writer();
        let write = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate).map_err(sql("begin design edit"))?;
        if let Some(request) = &receipt
            && let Some((revision, _)) = self.receipt(design, &tx.id, request.fingerprint)?
        {
            return Ok(Applied::Duplicate { revision });
        }
        let applied = self.apply_main_locked(design, expected, tx, author)?;
        if let Some(Receipt { fingerprint, result }) = receipt && matches!(applied, Applied::Applied { .. }) {
                write.execute(
                "INSERT INTO canvas_receipt (user_id, design_id, target_key, transaction_id, fingerprint, result) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![LOCAL_USER, design, MAIN, tx.id, fingerprint.as_slice(), result.to_string()],
            ).map_err(sql("save edit receipt"))?;
        }
        if matches!(applied, Applied::Applied { .. }) {
            for (page, guides) in pages {
                self.set_canvas_guides(design, page.as_deref(), guides)?;
            }
        }
        write.commit().map_err(sql("commit design edit"))?;
        if matches!(applied, Applied::Applied { .. }) {
            self.outbox.push(design, || Outgoing::new(Edit::Canvas { transaction: tx.clone(), assets: Vec::new() }, Vec::new()));
        }
        self.shared.publish(writer, design, &applied);
        Ok(applied)
    }

    /// Reserves `tx.id` for a request that changed nothing at `expected`, so an identical
    /// retry replays `receipt` instead of applying again. The revision does not advance.
    /// Returns `None` once recorded, or the stale or duplicate outcome that won instead.
    pub fn record_noop(&self, design: &str, expected: i64, key: &str, receipt: Receipt<'_>) -> Result<Option<Applied>, DbError> {
        let _writer = self.shared.writer();
        let write = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate).map_err(sql("begin no-op receipt"))?;
        if let Some((revision, _)) = self.receipt(design, key, receipt.fingerprint)? {
            return Ok(Some(Applied::Duplicate { revision }));
        }
        let revision = self.revision(design)?.ok_or_else(|| DbError::NotFound { design: design.into() })?;
        if revision != expected {
            return Ok(Some(Applied::Stale { revision }));
        }
        let tx = sheet_model::Transaction { id: key.to_owned(), ..sheet_model::Transaction::new("No change", Vec::new()) };
        let inserted = write.execute(
            "INSERT OR IGNORE INTO canvas_transaction (design_id, user_id, author_user_id, target_key, transaction_id, base_revision, revision, \"transaction\", created_at) VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?5, ?6, ?7)",
            params![design, LOCAL_USER, MAIN, key, revision, serde_json::to_string(&tx).map_err(|e| DbError::Invalid(e.to_string()))?, now_ms()],
        ).map_err(sql("reserve no-op key"))?;
        if inserted == 0 { return Err(reused_key()); }
        write.execute(
            "INSERT INTO canvas_receipt (user_id, design_id, target_key, transaction_id, fingerprint, result) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![LOCAL_USER, design, MAIN, key, receipt.fingerprint.as_slice(), receipt.result.to_string()],
        ).map_err(sql("save no-op receipt"))?;
        write.commit().map_err(sql("commit no-op receipt"))?;
        Ok(None)
    }

    /// Installs an import's assets and revisions together. A stale, failed, or duplicate
    /// transaction cannot leave asset rows behind. Large content-addressed blobs are safe
    /// to reuse even if the database write that staged one was rolled back.
    pub fn apply_import(&self, design: &str, expected: i64, tx: &sheet_model::Transaction, assets: &[ImportAsset<'_>]) -> Result<Applied, DbError> {
        self.apply_import_as(design, expected, tx, "editor", assets)
    }

    /// Like `apply_import`, logged as the work of `author` instead of the person at the editor.
    pub fn apply_import_as(&self, design: &str, expected: i64, tx: &sheet_model::Transaction, author: &str, assets: &[ImportAsset<'_>]) -> Result<Applied, DbError> {
        self.apply_import_with_progress_as(design, expected, tx, author, assets, &mut |_, _| {})
    }

    /// Like `apply_import_as`, with what `read` finds in the same transaction, so nothing
    /// another writer does to the design's comments falls in between. Skipped when stale.
    pub fn apply_import_then<T>(
        &self, design: &str, expected: i64, tx: &sheet_model::Transaction, author: &str, assets: &[ImportAsset<'_>],
        read: impl FnOnce(&Self) -> Result<Option<T>, DbError>,
    ) -> Result<(Applied, Option<T>), DbError> {
        self.import(design, expected, tx, author, assets, &mut |_, _| {}, |db, _| read(db))
    }

    /// Like `apply_import`, with operation progress for a background import worker.
    /// Asset writes, revision checks and publication keep the same atomic transaction.
    pub fn apply_import_with_progress(&self, design: &str, expected: i64, tx: &sheet_model::Transaction, assets: &[ImportAsset<'_>], progress: &mut dyn FnMut(usize, usize)) -> Result<Applied, DbError> {
        self.apply_import_with_progress_as(design, expected, tx, "editor", assets, progress)
    }

    /// Like `apply_import_with_progress`, logged as the work of `author`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_import_with_progress_as(&self, design: &str, expected: i64, tx: &sheet_model::Transaction, author: &str, assets: &[ImportAsset<'_>], progress: &mut dyn FnMut(usize, usize)) -> Result<Applied, DbError> {
        Ok(self.import(design, expected, tx, author, assets, progress, |_, _| Ok(None::<()>))?.0)
    }

    /// Public links can bring arbitrary image references through CSS, SVG or components.
    /// Guard them like guest images before any reader can see the new revision.
    pub fn apply_public_import(
        &self, design: &str, base: (i64, &Document), tx: &sheet_model::Transaction,
        assets: &[ImportAsset<'_>], progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Applied, DbError> {
        Ok(self.import(design, base.0, tx, "editor", assets, progress, |db, after| {
            db.guard_sources(design, base.1, after)?;
            Ok(None::<()>)
        })?.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn import<T>(
        &self, design: &str, expected: i64, tx: &sheet_model::Transaction, author: &str, assets: &[ImportAsset<'_>],
        progress: &mut dyn FnMut(usize, usize), read: impl FnOnce(&Self, &Document) -> Result<Option<T>, DbError>,
    ) -> Result<(Applied, Option<T>), DbError> {
        let writer = self.shared.writer();
        let write = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate).map_err(sql("begin import"))?;
        let applied = self.apply_main_progress_locked(design, expected, tx, author, progress)?;
        let mut files = Vec::new();
        let result = (|| {
            let mut found = None;
            if let Applied::Applied { document, .. } = &applied {
                for asset in assets {
                    self.save_asset(Some(design), &asset.id, &asset.name, asset.media_type, asset.bytes, &mut files)?;
                }
                found = read(self, document)?;
            }
            write.commit().map_err(sql("commit import"))?;
            if matches!(applied, Applied::Applied { .. }) {
                self.outbox.push(design, || {
                    let (assets, files) = remote::attached(assets);
                    Outgoing::new(Edit::Canvas { transaction: tx.clone(), assets }, files)
                });
            }
            self.shared.publish(writer, design, &applied);
            Ok((applied, found))
        })();
        if result.is_err() && !files.is_empty() {
            let _ = self.reclaim_asset_files(files.iter().map(String::as_str));
        }
        result
    }

    /// Read from the transaction log so standalone MCP writers work too. Don't replay
    /// old activity when someone returns to a parked tab or wakes their machine.
    pub fn recent_agent_edit(&self, design: &str, revision: i64) -> Result<Option<String>, DbError> {
        Ok(self.recent_agent_edits(design, revision.saturating_sub(1), revision)?.pop().map(|edit| edit.author))
    }

    pub fn recent_agent_edits(&self, design: &str, after: i64, through: i64) -> Result<Vec<AgentEdit>, DbError> {
        // Keep ordinary single-revision polling index-based. Only inspect the
        // operations when a layout or a parked tab skipped over another write.
        self.conn.prepare_cached(
            "SELECT author_user_id, created_at, CASE WHEN ?5 > ?4 + 1 THEN (
                 SELECT coalesce(json_extract(op.value, '$.node.id'), json_extract(op.value, '$.nodes[0].id'),
                                 json_extract(op.value, '$.id'), json_extract(op.value, '$.pageId'))
                 FROM json_each(t.\"transaction\", '$.operations') AS op
                 WHERE json_extract(op.value, '$.type') IN ('node.insert', 'subtree.insert', 'node.patch',
                       'node.move', 'layer.setState', 'interaction.set', 'page.setStage')
                 LIMIT 1
             ) END
             FROM canvas_transaction t
             WHERE user_id = ?1 AND design_id = ?2 AND target_key = ?3 AND revision > ?4 AND revision <= ?5
             AND author_user_id <> 'editor' AND author_user_id NOT LIKE 'guest:%' AND created_at >= ?6 ORDER BY revision",
        ).and_then(|mut stmt| stmt.query_map(
            params![LOCAL_USER, design, MAIN, after, through, now_ms() - 2500],
            |row| {
                let mut author: String = row.get(0)?;
                if let Some(i) = author.find("#chat_") { author.truncate(i); }
                Ok(AgentEdit { author, at_ms: row.get(1)?, layer: row.get(2)? })
            },
        )?.collect()).map_err(sql("check for recent agent edits"))
    }

    /// Every edit that took a design from revision `after` to `through`, oldest first. `None`
    /// when one isn't in the log: project files, a restored commit and the web editor's copy
    /// replace the document without an entry.
    pub fn edits_between(&self, design: &str, after: i64, through: i64) -> Result<Option<Vec<LoggedEdit>>, DbError> {
        // A receipt for a request that changed nothing keeps its revision.
        let edits = self.conn.prepare_cached(
            "SELECT revision, coalesce(author_user_id <> 'editor' AND author_user_id NOT LIKE 'guest:%', 0), coalesce(author_user_id, ''), \"transaction\"
             FROM canvas_transaction WHERE user_id = ?1 AND design_id = ?2 AND target_key = ?3
             AND revision > ?4 AND revision <= ?5 AND base_revision < revision ORDER BY revision",
        ).and_then(|mut stmt| stmt.query_map(
            params![LOCAL_USER, design, MAIN, after, through],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?.collect::<Result<Vec<(i64, bool, String, String)>, _>>()).map_err(sql("read the edits since a revision"))?;
        if !edits.iter().map(|(revision, ..)| *revision).eq(after + 1..=through) { return Ok(None); }
        Ok(edits.into_iter().map(|(_, agent, author, body)| {
            let chat = author.split_once('#').map(|(_, tag)| tag.to_owned());
            Some(LoggedEdit { agent, chat, transaction: serde_json::from_str(&body).ok()? })
        }).collect())
    }

    fn duplicate_revision(&self, design: &str, tx: &sheet_model::Transaction) -> Result<Option<i64>, DbError> {
        let logged = self.conn.query_row(
            "SELECT t.revision, t.\"transaction\", r.transaction_id IS NOT NULL FROM canvas_transaction t
             LEFT JOIN canvas_receipt r USING (user_id, design_id, target_key, transaction_id)
             WHERE t.user_id = ?1 AND t.design_id = ?2 AND t.target_key = ?3 AND t.transaction_id = ?4",
            params![LOCAL_USER, design, MAIN, tx.id],
            |r| Ok((r.get(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?)),
        ).optional().map_err(sql("read transaction log"))?;
        let Some((revision, body, generated)) = logged else { return Ok(None) };
        if generated || serde_json::from_str::<sheet_model::Transaction>(&body).as_ref().ok() != Some(tx) {
            return Err(reused_key());
        }
        Ok(Some(revision))
    }

    fn apply_main_locked(&self, design: &str, expected: i64, tx: &sheet_model::Transaction, author: &str) -> Result<Applied, DbError> {
        self.apply_main_progress_locked(design, expected, tx, author, &mut |_, _| {})
    }

    fn apply_main_progress_locked(&self, design: &str, expected: i64, tx: &sheet_model::Transaction, author: &str, progress: &mut dyn FnMut(usize, usize)) -> Result<Applied, DbError> {
        if let Some(revision) = self.duplicate_revision(design, tx)? {
            return Ok(Applied::Duplicate { revision });
        }
        let revision = self.revision(design)?.ok_or_else(|| DbError::NotFound { design: design.into() })?;
        if revision != expected {
            return Ok(Applied::Stale { revision });
        }
        // The check runs inside the same immediate transaction as the save.
        let current = self.design_for_transaction(design, tx)?.1;
        let (stored_author, scope) = if let Some((head, tag)) = author.split_once('#').filter(|(_, tag)| tag.starts_with("chat_")) {
            let (chat_tag, expected_turn) = match tag.split_once('@') {
                Some((chat_tag, turn)) => (chat_tag, Some(turn)),
                None => (tag, None),
            };
            let (active_turn, focus) = self.chat_turn(chat_tag)?;
            if expected_turn.is_some_and(|turn| turn != active_turn) {
                return Err(DbError::Invalid("This chat request is no longer active. Send a new message in Sheet.".into()));
            }
            if focus.design_id != design {
                return Err(DbError::Invalid("This chat is open on a different design. Use the supplied designId.".into()));
            }
            let stored = if expected_turn.is_some() { format!("{head}#{chat_tag}") } else { author.to_owned() };
            (stored, (!focus.selection.is_empty()).then(|| (current.clone(), focus.selection)))
        } else {
            (author.to_owned(), None)
        };
        let working = Arc::unwrap_or_clone(current);
        let result = working.apply_indexed_with_progress(tx, progress).map_err(|(operation, source)| DbError::Apply { design: design.into(), operation, source })?;
        let mut doc = result.document;
        if let Some((before, ids)) = scope { chat::check(&before, &doc, &ids)?; }
        doc.metadata.updated_at = now_ms() as f64;
        let revision = self.save(design, &doc, expected)?;
        let tx_json = serde_json::to_string(tx).map_err(|e| DbError::Invalid(e.to_string()))?;
        self.conn
            .prepare_cached(
                "INSERT INTO canvas_transaction (design_id, user_id, author_user_id, target_key, transaction_id, base_revision, revision, \"transaction\", created_at) VALUES (?1, ?2, ?3, 'main', ?4, ?5, ?6, ?7, ?8)",
            )
            .and_then(|mut stmt| stmt.execute(params![design, LOCAL_USER, stored_author, tx.id, expected, revision, tx_json, now_ms()]))
            .map_err(sql("log transaction"))?;
        let mut changed: Vec<String> = result.changed.into_iter().collect();
        changed.sort();
        Ok(Applied::Applied { revision, changed, document: Arc::new(doc), inverse: result.inverse })
    }

    pub fn assets(&self, scope: AssetScope<'_>) -> Result<Vec<(String, String, String, i64)>, DbError> {
        // Each filter and the order come from an index: `design_id` and `created_at` sit after
        // the image bytes in the row, so a scan reading them reads every image.
        let read = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?));
        let rows = match scope {
            AssetScope::Design(design) => self
                .conn
                .prepare_cached(
                    "SELECT id, name, media_type, size, created_at FROM asset WHERE user_id = ?1 AND design_id = ?2
                     UNION ALL SELECT id, name, media_type, size, created_at FROM asset WHERE user_id = ?1 AND design_id IS NULL
                     ORDER BY created_at DESC",
                )
                .and_then(|mut stmt| stmt.query_map(params![LOCAL_USER, design], read)?.collect::<Result<Vec<_>, _>>()),
            AssetScope::All => self
                .conn
                .prepare_cached("SELECT id, name, media_type, size FROM asset WHERE user_id = ?1 ORDER BY created_at DESC")
                .and_then(|mut stmt| stmt.query_map(params![LOCAL_USER], read)?.collect::<Result<Vec<_>, _>>()),
        };
        rows.map_err(sql("list assets"))
    }

    /// A number that changes when assets are added, removed or replaced. Caches of what was
    /// drawn with them (thumbnails, layouts) key on it, since none of that moves a design's
    /// revision. The counter is updated in the same transaction as the asset.
    pub fn asset_stamp(&self) -> Result<i64, DbError> {
        self.conn.prepare_cached("SELECT stamp FROM asset_clock WHERE id = 1")
            .and_then(|mut stmt| stmt.query_row([], |r| r.get(0)))
            .map_err(sql("read asset stamp"))
    }

    /// Whether a design's document could name a stored asset. When it can't, a change to
    /// the library's assets leaves what the design looks like alone. An escaped letter
    /// may spell a name, so it counts too.
    pub fn mentions_assets(&self, design: &str) -> Result<bool, DbError> {
        self.conn.prepare_cached("SELECT instr(canvas_document, 'asset') > 0 OR instr(canvas_document, '\\u') > 0 FROM design WHERE id = ?1 AND user_id = ?2")
            .and_then(|mut stmt| stmt.query_row(params![design, LOCAL_USER], |r| r.get::<_, Option<bool>>(0)).optional())
            .map(|found| found.flatten().unwrap_or(true))
            .map_err(sql("read a design's assets"))
    }

    /// The database file, or `None` for one in memory. Caches of what was read key on it.
    pub fn file(&self) -> Option<&str> {
        self.conn.path().filter(|p| !p.is_empty())
    }

    /// The current revision alone, cheap enough to poll.
    pub fn revision(&self, design: &str) -> Result<Option<i64>, DbError> {
        self.conn.prepare_cached("SELECT revision FROM design INDEXED BY design_head_idx WHERE id = ?1 AND user_id = ?2")
            .and_then(|mut stmt| stmt.query_row(params![design, LOCAL_USER], |r| r.get(0)).optional())
            .map_err(sql("read revision"))
    }

    /// Read a preview's revision, liveness and document from one SQLite snapshot,
    /// including when the document itself is already cached.
    pub fn live_document(&self, design: &str) -> Result<(i64, Arc<Document>), DbError> {
        let (summary, doc) = self.current_design(design)?;
        if summary.archived_at.is_some() {
            return Err(DbError::NotFound { design: design.into() });
        }
        Ok((summary.revision, doc))
    }

    pub fn live_design_revision(&self, design: &str) -> Result<Option<i64>, DbError> {
        self.conn.prepare_cached(
            "SELECT revision FROM design INDEXED BY design_head_idx WHERE id = ?1 AND user_id = ?2 AND archived_at IS NULL",
        ).and_then(|mut stmt| stmt.query_row(params![design, LOCAL_USER], |row| row.get(0)).optional())
            .map_err(sql("read live design revision"))
    }

    pub const MAX_ASSET_BYTES: usize = 1024 * 1024 * 1024;

    /// Stores an image asset, owned by `design` when given. Small assets keep the
    /// legacy inline representation.
    pub fn create_asset(&self, design: Option<&str>, name: &str, media_type: &str, bytes: &[u8]) -> Result<String, DbError> {
        let id = sheet_model::new_id("asset");
        self.add_asset(design, &id, name, media_type, bytes)?;
        Ok(id)
    }

    /// Begins a write, or joins the one already open, which commits both.
    fn write(&self, what: &'static str) -> Result<Option<rusqlite::Transaction<'_>>, DbError> {
        self.conn.is_autocommit().then(|| rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate))
            .transpose().map_err(sql(what))
    }

    fn commit(&self, write: Option<rusqlite::Transaction<'_>>, what: &'static str) -> Result<(), DbError> {
        write.map_or(Ok(()), rusqlite::Transaction::commit).map_err(sql(what))
    }

    fn add_asset(&self, design: Option<&str>, id: &str, name: &str, media_type: &str, bytes: &[u8]) -> Result<(), DbError> {
        self.insert_asset(design, id, name, media_type, bytes, false)
    }

    /// Check liveness in the same transaction as the insert, even if a design
    /// was archived while an agent was decoding its image.
    pub fn create_live_asset(&self, design: &str, name: &str, media_type: &str, bytes: &[u8]) -> Result<String, DbError> {
        let id = sheet_model::new_id("asset");
        self.insert_asset(Some(design), &id, name, media_type, bytes, true)?;
        Ok(id)
    }

    fn insert_asset(&self, design: Option<&str>, id: &str, name: &str, media_type: &str, bytes: &[u8], live_only: bool) -> Result<(), DbError> {
        let write = self.write("begin asset upload")?;
        if let Some(design) = design
            && (if live_only { self.live_design_revision(design)? } else { self.revision(design)? }).is_none()
        {
            return Err(DbError::NotFound { design: design.into() });
        }
        self.finish_asset(write, design, id, name, media_type, bytes)
    }

    /// A receipt belongs to this library and design, independently of canvas revisions.
    pub fn create_live_asset_once(&self, design: &str, key: &str, name: &str, media_type: &str, bytes: &[u8]) -> Result<(String, bool), DbError> {
        let fingerprint = upload_digest(&[name.as_bytes(), media_type.as_bytes(), bytes]);
        let write = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate)
            .map_err(sql("begin keyed upload"))?;
        if self.live_design_revision(design)?.is_none() {
            return Err(DbError::NotFound { design: design.into() });
        }
        let receipt = write.query_row(
            "SELECT asset_id, fingerprint FROM asset_upload_receipt WHERE design_id = ?1 AND user_id = ?2 AND retry_key = ?3",
            params![design, LOCAL_USER, key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)),
        ).optional().map_err(sql("read upload receipt"))?;
        if let Some((id, original)) = receipt {
            if original != fingerprint { return Err(reused_key()); }
            // Project sync may replace the contents of an existing asset ID.
            let matches: bool = write.query_row(
                "SELECT EXISTS(SELECT 1 FROM asset WHERE id = ?1 AND user_id = ?2 AND design_id = ?3
                    AND name = ?4 AND media_type = ?5 AND size = ?6)",
                params![id, LOCAL_USER, design, name, media_type, bytes.len() as i64], |r| r.get(0),
            ).map_err(sql("check uploaded asset"))?;
            if !matches || !self.asset_bytes(&id)?.is_some_and(|(_, data)| data == bytes) {
                return Err(DbError::Invalid("The original upload is missing or changed. Check the design before starting a new upload.".into()));
            }
            write.commit().map_err(sql("finish upload retry"))?;
            return Ok((id, true));
        }
        let token = upload_digest(&[LOCAL_USER.as_bytes(), design.as_bytes(), key.as_bytes()]);
        if write.execute("INSERT OR IGNORE INTO asset_upload_guard (token) VALUES (?1)", [token.as_slice()])
            .map_err(sql("reserve upload key"))? == 0
        {
            return Err(DbError::Invalid("This upload belongs to a deleted design. Check the restored design before starting a new upload.".into()));
        }
        let id = sheet_model::new_id("asset");
        write.execute(
            "INSERT INTO asset_upload_receipt (design_id, user_id, retry_key, asset_id, fingerprint) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![design, LOCAL_USER, key, id, fingerprint.as_slice()],
        ).map_err(sql("save upload receipt"))?;
        self.finish_asset(Some(write), Some(design), &id, name, media_type, bytes)?;
        Ok((id, false))
    }

    fn finish_asset(&self, write: Option<rusqlite::Transaction<'_>>, design: Option<&str>, id: &str, name: &str, media_type: &str, bytes: &[u8]) -> Result<(), DbError> {
        let mut files = Vec::new();
        let result = (|| {
            self.save_asset(design, id, name, media_type, bytes, &mut files)?;
            self.commit(write, "commit asset upload")?;
            self.outbox.push(design.unwrap_or_default(), || Outgoing::new(
                Edit::AddAsset { asset: AssetInfo { id: id.into(), name: name.into(), media_type: media_type.into(), size: bytes.len() as i64 } },
                vec![bytes.to_vec()],
            ));
            Ok(())
        })();
        if result.is_err() && !files.is_empty() {
            let _ = self.reclaim_asset_files(files.iter().map(String::as_str));
        }
        result
    }

    fn save_asset(&self, design: Option<&str>, id: &str, name: &str, media_type: &str, bytes: &[u8], files: &mut Vec<String>) -> Result<(), DbError> {
        if bytes.len() > Self::MAX_ASSET_BYTES {
            return Err(DbError::Invalid(format!("\"{name}\" exceeds the 1 GiB asset limit. Compress or resize the file and try again.")));
        }
        if !media_type.starts_with("image/") {
            return Err(DbError::Invalid(format!("\"{name}\" has an unsupported asset type ({media_type}).")));
        }
        let key = self.asset_dir.as_ref().filter(|_| bytes.len() > asset_files::INLINE_LIMIT)
            .map(|dir| asset_files::write(dir, id, bytes)).transpose()?;
        if let Some(key) = &key {
            files.push(key.clone());
        }
        let data = key.is_none().then(|| b64::encode(bytes));
        self.conn
            .execute(
                "INSERT INTO asset (id, user_id, name, media_type, size, storage_key, data, created_at, design_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![id, LOCAL_USER, name, media_type, bytes.len() as i64, key, data, now_ms(), design],
            )
            .map_err(sql("save asset"))?;
        Ok(())
    }

    pub fn delete_asset(&self, id: &str) -> Result<(), DbError> {
        self.delete_asset_if(id, |_| Ok(true)).map(|_| ())
    }

    /// Deletes image `id` if `allowed` says so. Nothing else can write between that check and the delete.
    pub fn delete_asset_if(&self, id: &str, allowed: impl FnOnce(&Db) -> Result<bool, DbError>) -> Result<bool, DbError> {
        let write = self.write("begin deleting asset")?;
        if !allowed(self)? {
            return Ok(false);
        }
        let owner = self.asset_owner(id)?.flatten();
        let key: Option<Option<String>> = self.conn.query_row(
            "DELETE FROM asset WHERE id = ?1 AND user_id = ?2 RETURNING storage_key",
            params![id, LOCAL_USER],
            |row| row.get(0),
        ).optional().map_err(sql("delete asset"))?;
        self.commit(write, "finish deleting asset")?;
        if let Some(Some(key)) = key {
            self.reclaim_asset_files(std::iter::once(key.as_str()))?;
        }
        self.outbox.push(owner.as_deref().unwrap_or_default(), || Outgoing::new(Edit::DeleteAsset { id: id.into() }, Vec::new()));
        Ok(true)
    }

    fn reclaim_asset_files<'a>(&self, keys: impl IntoIterator<Item = &'a str>) -> Result<(), DbError> {
        let Some(dir) = &self.asset_dir else { return Ok(()) };
        let write = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate)
            .map_err(sql("lock asset storage for cleanup"))?;
        for key in keys {
            if !asset_files::is_key(key) {
                continue;
            }
            let referenced: bool = write.query_row(
                "SELECT EXISTS(SELECT 1 FROM asset WHERE storage_key = ?1)", [key], |row| row.get(0),
            ).map_err(sql("check shared asset file"))?;
            if !referenced {
                match std::fs::remove_file(dir.join(key)) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(asset_files::io(error)),
                }
            }
        }
        write.commit().map_err(sql("finish asset cleanup"))
    }

    /// An asset's media type and decoded bytes.
    pub fn asset_bytes(&self, id: &str) -> Result<Option<(String, Vec<u8>)>, DbError> {
        use std::io::Read;
        let Some((media, size, mut reader)) = self.asset_reader(id)? else { return Ok(None) };
        let mut bytes = Vec::with_capacity(size);
        reader.read_to_end(&mut bytes).map_err(asset_files::io)?;
        Ok(Some((media, bytes)))
    }

    pub fn database_path(&self) -> Option<&Path> {
        self.conn.path().filter(|p| !p.is_empty()).map(Path::new)
    }

    /// Worker threads read assets without running migrations or acquiring a SQLite write lock.
    pub fn read_asset_at(path: &Path, id: &str) -> Result<Option<(String, Vec<u8>)>, DbError> {
        Self::open_assets(path)?.asset_bytes(id)
    }

    /// A read-only connection for a caller that reads many assets from the library at `path`.
    pub fn open_assets(path: &Path) -> Result<Db, DbError> {
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|source| DbError::Open { path: path.into(), source })?;
        conn.busy_timeout(BUSY_TIMEOUT).map_err(sql("set busy timeout"))?;
        Ok(Db { conn, asset_dir: Some(path.with_file_name("assets")), shared: Arc::default(), focus_stamp: Default::default(), retiring_chats: Default::default(), outbox: Default::default() })
    }

    /// Names the bytes stored under an asset's ID, which loading a project's files can replace.
    pub fn asset_version(&self, id: &str) -> Result<Option<String>, DbError> {
        self.conn.prepare_cached("SELECT coalesce('v' || generation, created_at || '-' || size || '-' || asset.rowid)
            FROM asset LEFT JOIN asset_version ON asset_id = asset.id WHERE asset.id = ?1 AND user_id = ?2")
            .and_then(|mut find| find.query_row(params![id, LOCAL_USER], |r| r.get(0)).optional())
            .map_err(sql("read an asset's version"))
    }

    /// Opens the asset as a stream. Sidecar assets can go directly to an HTTP response.
    pub fn asset_reader(&self, id: &str) -> Result<Option<(String, usize, Box<dyn std::io::Read + Send>)>, DbError> {
        let row = self.conn.query_row(
            "SELECT media_type, data, storage_key FROM asset WHERE id = ?1 AND user_id = ?2",
            params![id, LOCAL_USER],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?)),
        ).optional().map_err(sql("read asset"))?;
        let Some((media, data, key)) = row else { return Ok(None) };
        if let Some(data) = data {
            let body = data.split_once(',').map(|(_, b)| b).unwrap_or(&data);
            return Ok(b64::decode(body).map(|bytes| {
                let len = bytes.len();
                let reader: Box<dyn std::io::Read + Send> = Box::new(std::io::Cursor::new(bytes));
                (media, len, reader)
            }));
        }
        match (self.asset_dir.as_deref(), key.as_deref()) {
            (Some(dir), Some(key)) => asset_files::read(dir, key, media),
            _ => Ok(None),
        }
    }

    pub fn asset(&self, id: &str) -> Result<Option<(String, String)>, DbError> {
        self.conn
            .query_row("SELECT media_type, data FROM asset WHERE id = ?1 AND user_id = ?2", params![id, LOCAL_USER], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
            .optional()
            .map(|o| o.and_then(|(t, d)| d.map(|d| (t, d))))
            .map_err(sql("read asset"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_library_keeps_the_release_database_and_its_siblings_separate() {
        let root = Path::new("data");
        let release = library_path(root, false);
        let dev = library_path(root, true);
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            assert_eq!(release, root.join("Sheet/sheet.db"));
            assert_eq!(dev, root.join("Sheet Dev/sheet.db"));
        } else {
            assert_eq!(release, root.join("sheet/sheet.db"));
            assert_eq!(dev, root.join("sheet-dev/sheet.db"));
        }
        assert_ne!(release.with_file_name("assets"), dev.with_file_name("assets"));
    }

    #[test]
    fn asset_versions_survive_reopening_and_distinguish_reused_rows() {
        let dir = tempfile::tempdir().expect("folder");
        let path = dir.path().join("sheet.db");
        let db = Db::open(&path).expect("db");
        let insert = |data: &str| db.conn.execute(
            "INSERT INTO asset (id,user_id,name,media_type,size,data,created_at) VALUES ('a',?1,'a','image/png',3,?2,123)",
            params![LOCAL_USER, data],
        ).expect("insert");
        let version = || db.asset_version("a").expect("version").expect("stored");
        insert("YWJj");
        let first = version();
        db.conn.execute("DELETE FROM asset WHERE id = 'a'", []).expect("delete");
        insert("ZGVm");
        let second = version();
        assert_ne!(first, second);
        assert_eq!(Db::open(&path).expect("reopen").asset_version("a").expect("version"), Some(second.clone()));
        db.conn.execute("UPDATE asset SET data = 'Z2hp' WHERE id = 'a'", []).expect("replace");
        assert_ne!(version(), second);
    }

    #[test]
    fn concurrent_uploads_commit_one_receipt_and_one_asset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sheet.db");
        let db = Db::open(&path).unwrap();
        let design = db.create("Artwork").unwrap().id;
        let stamp = db.asset_stamp().unwrap();
        let start = std::sync::Barrier::new(2);
        let upload = || {
            let worker = Db::open_worker(&path).unwrap();
            start.wait();
            worker.create_live_asset_once(&design, "one", "Cover", "image/png", b"original").unwrap()
        };
        let id = std::thread::scope(|scope| {
            let other = scope.spawn(upload);
            let id = upload();
            let (other_id, replay) = other.join().unwrap();
            assert_eq!(other_id, id.0);
            assert_ne!(replay, id.1);
            id.0
        });
        assert_eq!(db.asset_stamp().unwrap(), stamp + 1);
        db.conn.execute("UPDATE asset SET data = ?1 WHERE id = ?2", params![b64::encode(b"replaced"), id]).unwrap();
        for bytes in [b"original", b"replaced"] {
            assert!(db.create_live_asset_once(&design, "one", "Cover", "image/png", bytes).is_err());
        }
        db.delete_confirmed(&design).unwrap();
        assert_eq!(db.conn.query_row("SELECT count(*) FROM asset_upload_receipt", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

    #[test]
    fn migration_preserves_old_uploads_and_retires_keys_after_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sheet.db");
        let db = Db::open(&path).unwrap();
        let design = db.create("Cover").unwrap().id;
        let upload = |db: &Db| db.create_live_asset_once(&design, "k", "Cover", "image/png", b"pixels");
        let (id, _) = upload(&db).unwrap();
        db.conn.execute_batch("DROP TABLE asset_upload_guard").unwrap();
        drop(db);
        let db = Db::open(&path).unwrap();
        assert_eq!(upload(&db).unwrap(), (id, true));
        db.delete_confirmed(&design).unwrap();
        db.create_as(design.clone(), "Restored").unwrap();
        let stamp = db.asset_stamp().unwrap();
        assert!(matches!(upload(&db), Err(DbError::Invalid(_))));
        assert_eq!(db.asset_stamp().unwrap(), stamp);
    }

    #[test]
    fn deletion_retires_receipts_written_during_a_server_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sheet.db");
        let db = Db::open(&path).unwrap();
        let design = db.create("Cover").unwrap().id;
        let upload = |db: &Db| db.create_live_asset_once(&design, "k", "Cover", "image/png", b"pixels");
        upload(&db).unwrap();
        // Older servers write a receipt without populating the existing guard table.
        db.conn.execute("DELETE FROM asset_upload_guard", []).unwrap();
        drop(db);
        let db = Db::open(&path).unwrap();
        db.delete_confirmed(&design).unwrap();
        db.create_as(design.clone(), "Restored").unwrap();
        let stamp = db.asset_stamp().unwrap();
        assert!(matches!(upload(&db), Err(DbError::Invalid(_))));
        assert_eq!(db.asset_stamp().unwrap(), stamp);
    }

    #[test]
    fn failed_upload_does_not_reserve_a_retry_key() {
        let db = Db::in_memory().unwrap();
        let design = db.create("Artwork").unwrap().id;
        db.conn.execute_batch("CREATE TRIGGER refuse_asset BEFORE INSERT ON asset BEGIN SELECT RAISE(ABORT, 'refused'); END;").unwrap();
        assert!(db.create_live_asset_once(&design, "one", "Cover", "image/png", b"original").is_err());
        db.conn.execute_batch("DROP TRIGGER refuse_asset").unwrap();
        let (id, replay) = db.create_live_asset_once(&design, "one", "Other", "image/png", b"changed").unwrap();
        assert!(!replay);
        assert_eq!(db.asset_bytes(&id).unwrap().unwrap().1, b"changed");
    }

    #[test]
    fn confirmed_deletion_commits_once_or_leaves_the_active_design_intact() {
        let db = Db::in_memory().expect("db");
        let id = db.create("Canvas").expect("design").id;
        let generation = db.edit_generation();
        db.conn.execute_batch("CREATE TRIGGER refuse_delete BEFORE DELETE ON design
            BEGIN SELECT RAISE(ABORT, 'refused'); END;").expect("block deletion");
        assert!(db.delete_confirmed(&id).is_err());
        assert!(db.get(&id).expect("kept design").summary.archived_at.is_none());
        assert_eq!(db.edit_generation(), generation);

        db.conn.execute_batch("DROP TRIGGER refuse_delete").expect("allow deletion");
        db.delete_confirmed(&id).expect("delete");
        assert!(matches!(db.get(&id), Err(DbError::NotFound { .. })));
        assert!(db.design_heads(Listing::Archived).expect("archives").is_empty());
        assert_eq!(db.edit_generation(), generation + 1);
    }

    #[test]
    fn a_failed_camera_batch_keeps_the_previous_view() {
        let db = Db::in_memory().expect("db");
        let id = db.create("Canvas").expect("design").id;
        db.set_page_camera(&id, None, [9., 2.], 1.5).expect("initial camera");
        let cameras = [(None, ([1., 2.], 2.)), (Some("second".to_owned()), ([0., 1.], f32::NAN))].into();
        assert!(db.set_page_cameras(&id, &cameras).is_err());
        assert_eq!(db.page_cameras(&id).expect("read"), vec![(None, [9., 2.], 1.5)]);
    }

    #[test]
    fn active_names_only_reads_the_requested_designs() {
        let db = Db::in_memory().expect("db");
        let [a, b, archived] = ["A", "B", "Old"].map(|name| db.create(name).expect("design").id);
        db.set_archived(&archived, true).expect("archive");
        let read = |ids: &[&str]| db.active_names(ids.iter().copied()).expect("names");
        assert_eq!(read(&[&b, &archived, "missing"]), [(b.clone(), "B".to_owned(), db.revision(&b).expect("read").expect("revision"))]);
        assert_eq!(read(&[&a, &b]).len(), 2);
        assert!(read(&[]).is_empty());
        let plan: Vec<String> = db.conn.prepare("EXPLAIN QUERY PLAN SELECT d.name FROM json_each('[]') AS wanted
            CROSS JOIN design AS d INDEXED BY design_head_idx ON d.user_id = 'x' AND d.id = wanted.value WHERE d.archived_at IS NULL")
            .expect("plan").query_map([], |r| r.get(3)).expect("plan").collect::<Result<_, _>>().expect("plan");
        assert!(plan.iter().any(|step| step.contains("COVERING INDEX design_head_idx (user_id=? AND id=?")), "{plan:?}");
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn focus_only_uses_the_session_for_its_own_stamp() {
        let db = Db::in_memory().expect("db");
        let focus = EditorFocus { design_id: db.create("Canvas").expect("design").id, ..Default::default() };
        db.set_editor_focus(&focus).expect("publish");
        let old = now_ms() - 60_000;
        db.conn.execute("UPDATE editor_focus SET updated_at = ?1", [old]).expect("different stamp");
        assert_eq!(db.editor_focus().expect("stale"), None);
        db.conn.execute("DELETE FROM editor_session", []).expect("remove session");
        db.conn.execute("UPDATE editor_focus SET updated_at = ?1", [now_ms()]).expect("fresh focus");
        assert_eq!(db.editor_focus().expect("read").map(|(f, _)| f), Some(focus));
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn legacy_focus_renewal_keeps_the_session_stamp_and_respects_a_new_owner() {
        let dir = tempfile::tempdir().expect("catalog");
        let path = dir.path().join("renew.db");
        let db = Db::open(&path).expect("db");
        let other = Db::open_worker(&path).expect("other window");
        let focus = EditorFocus { design_id: db.create("Canvas").expect("design").id, ..Default::default() };
        db.set_editor_focus(&focus).expect("publish");
        let old = now_ms() - 60_000;
        db.conn.execute("UPDATE editor_focus SET updated_at = ?1", [old]).expect("age focus");
        db.conn.execute("UPDATE editor_session SET stamp = ?1", [old]).expect("age session");
        db.focus_stamp.set(Some(old));
        db.refresh_editor_focus().expect("normal idle");
        assert_eq!(db.focus_stamp.get(), Some(old));
        db.renew_editor_focus().expect("legacy renewal");
        let stamp: i64 = other.conn.query_row("SELECT updated_at FROM editor_focus f JOIN editor_session s
            ON s.user_id = f.user_id AND s.stamp = f.updated_at WHERE updated_at >= ?1",
            [now_ms() - 30_000], |r| r.get(0)).expect("both readers can use the same focus");
        assert_eq!(db.focus_stamp.get(), Some(stamp));
        let newer = EditorFocus { selection: vec!["new".into()], ..focus };
        other.set_editor_focus(&newer).expect("new owner");
        db.focus_stamp.set(Some(old));
        db.renew_editor_focus().expect("outdated renewal");
        assert!(db.focus_stamp.get().is_none());
        assert_eq!(other.editor_focus().expect("read").expect("focus").0, newer);
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn only_the_same_live_session_can_keep_an_idle_selection() {
        let dir = tempfile::tempdir().expect("catalog");
        let path = dir.path().join("idle.db");
        let db = Db::open(&path).expect("db");
        let reader = Db::open_worker(&path).expect("second connection");
        let focus = EditorFocus { design_id: db.create("Canvas").expect("design").id, ..Default::default() };
        db.set_editor_focus(&focus).expect("publish");
        let old = now_ms() - 120_000;
        db.conn.execute("UPDATE editor_focus SET updated_at = ?1", [old]).expect("age");
        db.conn.execute("UPDATE editor_session SET stamp = ?1", [old]).expect("age lease");
        assert_eq!(reader.editor_focus().expect("read"), Some((focus, old)));
        db.conn.execute("UPDATE editor_session SET started = started - 1", []).expect("reuse pid");
        assert_eq!(reader.editor_focus().expect("stale"), None);
    }

    #[test]
    fn a_stale_editor_cannot_clear_newer_focus_or_claim_an_archived_design() {
        let dir = tempfile::tempdir().expect("directory");
        let path = dir.path().join("test.db");
        let first = Db::open(&path).expect("first");
        let second = Db::open_worker(&path).expect("second");
        let id = first.create("Poster").expect("design").id;
        let focus = EditorFocus { design_id: id.clone(), ..Default::default() };
        first.set_editor_focus(&focus).expect("publish");
        second.set_editor_focus(&focus).expect("republish");
        first.clear_editor_focus().expect("first closes");
        assert!(first.editor_focus().expect("second active").is_some());
        second.clear_editor_focus().expect("second closes");
        assert!(first.editor_focus().expect("none").is_none());
        first.set_editor_focus(&focus).expect("reopen");
        first.conn.execute("UPDATE editor_focus SET updated_at=0", []).expect("abandon");
        assert!(second.editor_focus().expect("expired").is_none());
        first.set_editor_focus(&focus).expect("reopen");
        first.set_archived(&id, true).expect("archive");
        assert!(second.editor_focus().expect("archived").is_none());
        first.delete(&id).expect("delete");
        assert!(second.editor_focus().expect("deleted").is_none());
    }

    #[test]
    fn failed_import_cleanup_protects_named_tabs_and_concurrent_changes() {
        let db = Db::in_memory().unwrap();
        let blank = db.create("Card").unwrap();
        assert!(!db.archive_untouched(&blank.id).unwrap());
        assert!(!db.archive_untouched_named(&blank.id, "Other").unwrap());
        assert!(db.archive_untouched_named(&blank.id, "Card").unwrap());

        let renamed = db.create("Card").unwrap();
        db.rename(&renamed.id, "Keep").unwrap();
        assert!(!db.archive_untouched_named(&renamed.id, "Card").unwrap());

        let edited = db.create("Card").unwrap();
        let mut doc = db.get(&edited.id).unwrap().document;
        doc.name = "Changed".into();
        db.save(&edited.id, &doc, 0).unwrap();
        assert!(!db.archive_untouched_named(&edited.id, "Card").unwrap());

        let commented = db.create("Card").unwrap();
        db.create_comment(&commented.id, "layer", "Card", "Keep this").unwrap();
        assert!(!db.archive_untouched_named(&commented.id, "Card").unwrap());

        let illustrated = db.create("Card").unwrap();
        db.create_asset(Some(&illustrated.id), "Picture", "image/png", b"picture").unwrap();
        assert!(!db.archive_untouched_named(&illustrated.id, "Card").unwrap());
    }

    #[test]
    fn named_lookup_only_pairs_a_local_active_match_with_its_document() {
        let mut db = Db::in_memory().expect("db");
        let design = db.create("Board").expect("design");
        let other = db.create("Board").expect("duplicate");
        db.create("Board 2").expect("other name");
        assert_eq!(db.active_heads_named("Board").expect("both").len(), 2);
        assert!(db.active_heads_named("board").expect("case sensitive").is_empty());
        db.set_archived(&other.id, true).expect("archive duplicate");
        assert_eq!(db.active_heads_named("Board").expect("one active").len(), 1);
        let DesignLookup::Unique(summary, doc) = db.lookup_design("Board").expect("lookup") else { panic!("unique active name") };
        assert_eq!(summary.id, design.id);
        assert_eq!(doc.name, "Board");

        let listed = db.design_heads(Listing::Active).expect("owner's list");
        db.record_edits();
        db.take_list(listed.clone());
        db.rename(&design.id, "Local rename").expect("rename local copy");
        assert_eq!(db.active_heads_named("Board").expect("owner's name")[0].id, design.id);
        assert!(db.active_heads_named("Local rename").expect("no local fallback").is_empty());
        assert!(matches!(db.lookup_design("Board"), Ok(DesignLookup::List(rows)) if rows == listed));
    }

    #[test]
    #[ignore = "million-node SQLite round trip"]
    fn large_design_reopens_at_the_limit_and_rejects_an_oversized_save() {
        use sheet_model::{MAX_NODES, Node, TextNode, frames::{PageSpec, page_node}};

        let dir = tempfile::tempdir().expect("folder");
        let path = dir.path().join("sheet.db");
        let db = Db::open(&path).expect("database");
        let id = db.create("Large design").expect("design").id;
        let mut doc = db.get(&id).expect("read").document;
        for i in 0..50 {
            let page = page_node(PageSpec { name: "Screens", order: i as f64, width: 1440., height: 900., open: true, background: None });
            doc.roots.push(page.id().to_owned());
            doc.nodes.insert(page.id().to_owned(), page);
        }
        let add = |doc: &mut Document, i: usize| {
            let parent_id = Some(doc.roots[i % doc.roots.len()].clone());
            let id = format!("text-{i}");
            doc.nodes.insert(id.clone(), Node::Text(TextNode { id, parent_id, order: i as f64, text: "Title".into() }));
        };
        for i in doc.roots.len()..MAX_NODES { add(&mut doc, i); }
        let revision = db.save(&id, &doc, 0).expect("last layer");
        add(&mut doc, MAX_NODES);
        assert!(matches!(db.save(&id, &doc, revision), Err(DbError::Apply { source: sheet_model::ApplyError::TooManyNodes, .. })));
        drop(doc);
        drop(db);
        let reopened = Db::open_existing(&path).expect("cold open").get(&id).expect("read");
        assert_eq!(reopened.summary.revision, revision);
        assert_eq!(reopened.document.node_count(), MAX_NODES);
    }

    #[test]
    fn renames_reach_warm_snapshots_without_changing_revision() {
        let db = Db::in_memory().expect("db");
        let id = db.create("Untitled").expect("new").id;
        db.current_design(&id).expect("load");
        db.rename(&id, "Type practice").expect("rename");
        let (head, doc) = db.current_design(&id).expect("read");
        assert_eq!(head.revision, 0);
        assert_eq!(doc.name, "Type practice");
        assert_eq!(db.get(&id).expect("record").document.name, doc.name);
    }

    #[test]
    fn transient_selection_skips_busy_writer_and_restores_normal_save_timeout() {
        let dir = tempfile::tempdir().expect("directory");
        let path = dir.path().join("test.db");
        let editor = Db::open(&path).expect("open");
        let agent = Db::open(&path).expect("agent");
        let focus = EditorFocus {
            design_id: editor.create("Canvas").expect("create").id,
            page_id: None, selection: vec!["first".into()],
        };
        agent.conn.execute_batch("BEGIN IMMEDIATE").expect("reserve writer");
        assert!(editor.try_set_editor_focus(&focus).is_err());
        let timeout: u64 = editor.conn.query_row("PRAGMA busy_timeout", [], |r| r.get(0)).expect("timeout");
        assert_eq!(u128::from(timeout), BUSY_TIMEOUT.as_millis());
        agent.conn.execute_batch("ROLLBACK").expect("release writer");
        assert!(agent.editor_focus().expect("unpublished").is_none());
        let latest = EditorFocus { selection: vec!["latest".into()], ..focus };
        editor.try_set_editor_focus(&latest).expect("retry");
        assert_eq!(agent.editor_focus().expect("focus").expect("selection").0, latest);
    }

    #[test]
    fn a_cached_preview_still_checks_the_design_in_the_snapshot_read() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("sheet.db");
        let editor = Db::open(&path).expect("editor");
        let reader = Db::open_worker(&path).expect("worker");
        let id = editor.create("Preview").expect("design").id;
        let (revision, warm) = reader.live_document(&id).expect("live");
        assert_eq!(reader.live_design_revision(&id).expect("check"), Some(revision));
        editor.set_archived(&id, true).expect("archive");
        assert!(matches!(reader.live_document(&id), Err(DbError::NotFound { .. })));
        assert_eq!(reader.live_design_revision(&id).expect("check"), None);
        assert!(Arc::ptr_eq(&warm, &reader.current_design(&id).expect("editor access").1));
    }

    #[test]
    fn receipts_roll_back_with_edits_and_cannot_be_replayed_as_raw_transactions() {
        let db = Db::in_memory().expect("db");
        let design = db.create("Receipts").expect("design").id;
        let tx = sheet_model::Transaction::new("Rename", vec![sheet_model::Operation::PageSetName { name: Some("Saved".into()) }]);
        let result = serde_json::json!({"rootIds":["root"]});
        {
            let save = || db.apply_canvas(&design, 0, &tx, "agent", Some(Receipt { fingerprint: &[42; 32], result: &result }));
            let retry = || db.receipt(&design, &tx.id, &[42; 32]).expect("read");
            db.conn.execute_batch("CREATE TRIGGER fail_receipt BEFORE INSERT ON canvas_receipt BEGIN SELECT RAISE(ABORT, 'test'); END;").expect("trigger");
            let generation = db.edit_generation();
            assert!(save().is_err());
            assert_eq!(generation, db.edit_generation());
            assert_eq!(db.live_design_revision(&design).expect("revision"), Some(0));
            assert_eq!(retry(), None);
            db.conn.execute_batch("DROP TRIGGER fail_receipt;").expect("restore");
            assert!(matches!(save(), Ok(Applied::Applied { revision: 1, .. })));
            assert!(matches!(save(), Ok(Applied::Duplicate { revision: 1 })));
            assert_eq!(retry(), Some((1, result.clone())));
            assert!(db.receipt(&design, &tx.id, &[41; 32]).is_err());
            assert!(db.apply_canvas(&design, 0, &tx, "agent", None).is_err());
        }
    }

    #[test]
    fn public_import_guards_new_picture_sources_only_on_commit() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("sheet.db");
        let db = Db::open(&path).unwrap();
        let id = db.create("Import").unwrap().id;
        let (_, before) = db.current_design(&id).unwrap();
        let plan = before.import_html(r#"<img src="local.png">"#, sheet_model::html::Target::Append { parent: None }).unwrap();
        db.apply_import(&id, 0, &sheet_model::Transaction::new("Existing", plan.operations), &[]).unwrap();
        let (_, before) = db.current_design(&id).unwrap();
        let other = db.create("Other").unwrap().id;
        let existing = before.import_html(r#"<img src="existing.png">"#, sheet_model::html::Target::Append { parent: None }).unwrap();
        db.apply_import(&other, 0, &sheet_model::Transaction::new("Other", existing.operations), &[]).unwrap();
        let plan = before.import_html(r#"<div style="background:url('shared.png')"><img src="existing.png"></div>"#, sheet_model::html::Target::Append { parent: None }).unwrap();
        let tx = sheet_model::Transaction::new("Public", plan.operations);
        let import = |rev| db.apply_public_import(&id, (rev, &before), &tx, &[], &mut |_, _| {});
        assert!(matches!(import(0), Ok(Applied::Stale { .. })));
        assert!(!Db::is_guest_source(&path, "shared.png"));
        assert!(matches!(import(1), Ok(Applied::Applied { .. })));
        assert!(Db::is_guest_source(&path, "shared.png"));
        assert!(Db::is_guest_source(&path, "computed.png"));
        assert!(!Db::is_guest_source(&path, "local.png"));
        assert!(!Db::is_guest_source(&path, "existing.png"));
    }

    #[test]
    fn import_assets_and_transaction_commit_or_roll_back_together() {
        let db = Db::in_memory().expect("db opens");
        let design = db.create("Import").expect("design");
        let tx = sheet_model::Transaction::new("Import", vec![sheet_model::Operation::PageSetName { name: Some("Imported page".into()) }]);
        {
            let assets = [
                ImportAsset::new("valid.png".into(), "image/png", b"sample bytes"),
                ImportAsset::new("bad.zip".into(), "application/zip", b"sample bytes"),
            ];
            let seen = db.edit_generation();
            let mut progress = Vec::new();
            assert!(db.apply_import_with_progress(&design.id, 0, &tx, &assets, &mut |done, total| progress.push((done, total))).is_err());
            assert_eq!(progress, vec![(0, 1), (1, 1)], "completed operations don't imply assets or the document committed");
            assert_eq!(seen, db.edit_generation(), "rolled back imports must not wake readers");
            assert!(db.assets(AssetScope::All).expect("asset library").iter().all(|entry| entry.0 != assets[0].id()));
            let record = db.get(&design.id).unwrap();
            let (revision, doc) = (record.summary.revision, record.document);
            assert_eq!(revision, 0, "the document and log roll back with asset rows");
            assert!(doc.metadata.page_one_name.is_none());
            assert!(matches!(db.apply_import(&design.id, 0, &tx, &assets[..1]), Ok(Applied::Applied { revision: 1, .. })));
            let retry = ImportAsset::new("retry.png".into(), "image/png", b"sample bytes");
            progress.clear();
            assert!(matches!(db.apply_import_with_progress(&design.id, 0, &tx, &[retry], &mut |done, total| progress.push((done, total))), Ok(Applied::Duplicate { revision: 1 })));
            assert!(progress.is_empty(), "a duplicate must not replay operations");
            let stale = sheet_model::Transaction::new("Stale", tx.operations.clone());
            assert!(matches!(db.apply_import_with_progress(&design.id, 0, &stale, &[], &mut |done, total| progress.push((done, total))), Ok(Applied::Stale { revision: 1 })));
            assert!(progress.is_empty(), "a stale import must not apply anything");
            assert_eq!(db.assets(AssetScope::All).unwrap().iter().filter(|entry| entry.0 == assets[0].id()).count(), 1);
        }
        assert_eq!(db.assets(AssetScope::All).unwrap().len(), 1);
    }

    #[test]
    fn imports_are_logged_under_the_agent_that_made_them() {
        let db = Db::in_memory().expect("db opens");
        let design = db.create("Import").expect("design").id;
        let import = |name: &str| sheet_model::Transaction::new("Import", vec![sheet_model::Operation::PageSetName { name: Some(name.into()) }]);
        let logged = |revision: i64| db.conn.query_row(
            "SELECT author_user_id FROM canvas_transaction WHERE design_id = ?1 AND target_key = 'main' AND revision = ?2",
            params![design, revision], |r| r.get::<_, String>(0),
        ).expect("logged author");
        let recent = || db.recent_agent_edits(&design, 0, 3).expect("recent edits").into_iter().map(|edit| edit.author).collect::<Vec<_>>();

        assert!(matches!(db.apply_import(&design, 0, &import("By hand"), &[]), Ok(Applied::Applied { revision: 1, .. })));
        assert!(matches!(db.apply_import_with_progress(&design, 1, &import("By a worker"), &[], &mut |_, _| {}), Ok(Applied::Applied { revision: 2, .. })));
        assert_eq!([logged(1), logged(2)], ["editor", "editor"]);
        assert!(recent().is_empty(), "a person's import is not agent activity");

        assert!(matches!(db.apply_import_as(&design, 2, &import("By an agent"), "Codex", &[]), Ok(Applied::Applied { revision: 3, .. })));
        assert_eq!(logged(3), "Codex");
        assert_eq!(db.recent_agent_edit(&design, 3).expect("recent edit").as_deref(), Some("Codex"));
        assert_eq!(recent(), ["Codex"], "only the agent's import surfaces");
    }

    #[test]
    fn edits_between_revisions_are_whole_or_absent() {
        let db = Db::in_memory().expect("db opens");
        let design = db.create("Log").expect("design").id;
        let named = |name: &str| sheet_model::Transaction::new("Name", vec![sheet_model::Operation::PageSetName { name: Some(name.into()) }]);
        let sent = [("editor", named("One")), ("Claude 2", named("Two")), ("guest:Agent", named("Three"))];
        for (revision, (author, tx)) in sent.iter().enumerate() {
            assert!(matches!(db.apply(&design, revision as i64, tx, author), Ok(Applied::Applied { .. })));
        }
        db.record_noop(&design, 3, "same", Receipt { fingerprint: &[0; 32], result: &serde_json::json!({}) }).expect("no-op");
        let between = |after, through| db.edits_between(&design, after, through).expect("read")
            .map(|edits| edits.into_iter().map(|edit| (edit.agent, edit.transaction)).collect::<Vec<_>>());
        let [one, two, three] = sent.map(|(_, tx)| tx);
        assert_eq!(between(0, 3), Some(vec![(false, one), (true, two.clone()), (false, three)]));
        assert_eq!(between(1, 2), Some(vec![(true, two)]));
        assert_eq!(between(0, 4), None, "a revision nobody has written");
        // Project files and restores save without a log entry.
        let doc = db.get(&design).expect("read").document;
        db.save(&design, &doc, 3).expect("save");
        db.apply(&design, 4, &named("Five"), "Claude").expect("edit");
        assert_eq!(between(0, 5), None);
        assert_eq!(between(4, 5).expect("logged").len(), 1);
    }

    #[test]
    fn legacy_deep_design_keeps_its_assets_private_during_migration() {
        let db = Db::in_memory().expect("db");
        let design = db.create("Deep").expect("design").id;
        let other = db.create("Other").expect("other design").id;
        let asset = db.create_asset(None, "logo.png", "image/png", b"logo").expect("asset");
        let mut doc = db.get(&design).expect("read").document;
        doc.roots.push("0".into());
        for i in 0..=sheet_model::MAX_ELEMENT_DEPTH {
            doc.nodes.insert(i.to_string(), sheet_model::Node::Element(sheet_model::ElementNode {
                id: i.to_string(), parent_id: i.checked_sub(1).map(|parent| parent.to_string()), order: 1.,
                namespace: sheet_model::Namespace::Html, tag: "div".into(), attributes: Default::default(),
                styles: [("background-image".into(), format!("url('asset:{asset}')"))].into(),
            }));
        }
        db.save(&design, &doc, 0).expect("legacy row");
        db.conn.execute_batch("DROP INDEX asset_design_idx; ALTER TABLE asset DROP COLUMN design_id;").expect("old schema");
        migrate_asset_scope(&db.conn).expect("migrate");
        assert_eq!(db.assets(AssetScope::Design(&design)).expect("owner")[0].0, asset);
        assert!(db.assets(AssetScope::Design(&other)).expect("other assets").is_empty());
        assert!(matches!(db.get(&design), Err(DbError::Document { source: sheet_model::ParseError::TooDeep, .. })));
    }

    #[test]
    fn migration_gives_legacy_assets_to_the_design_that_uses_them() {
        let db = Db::in_memory().expect("db opens");
        let note = db.create("Only a note").expect("design");
        let design = db.create("Uses it").expect("design");
        let used = db.create_asset(None, "used.png", "image/png", b"u").expect("used asset");
        let linked = db.create_asset(None, "linked.png", "image/png", b"u").expect("linked asset");
        let loose = db.create_asset(None, "loose.png", "image/png", b"l").expect("loose asset");
        let save = |design: &DesignSummary, tag: &str, attributes: sheet_model::Props, styles| {
            let mut doc = db.get(&design.id).expect("record").document;
            let id = "layer".to_owned();
            doc.roots.push(id.clone());
            doc.nodes.insert(id.clone(), sheet_model::Node::Element(sheet_model::ElementNode {
                id, parent_id: None, order: 0.0, namespace: sheet_model::Namespace::Html,
                tag: tag.into(), attributes, styles,
            }));
            db.save(&design.id, &doc, design.revision).expect("save legacy document");
        };
        save(&note, "div", [("title".into(), format!("/api/asset/{used}"))].into(), Default::default());
        save(&design, "img", [("src".into(), format!("asset:{used}?v=1"))].into(),
            [("background-image".into(), format!("url('/api/asset/{linked}#sample')"))].into());
        db.conn.execute_batch("DROP INDEX asset_design_idx; ALTER TABLE asset DROP COLUMN design_id;").expect("old schema");
        migrate_asset_scope(&db.conn).expect("migrate");
        migrate_asset_scope(&db.conn).expect("migrate again");
        let owner = |id: &str| db.conn.query_row("SELECT design_id FROM asset WHERE id = ?1", params![id], |r| r.get::<_, Option<String>>(0)).expect("owner");
        assert_eq!(owner(&used), Some(design.id.clone()));
        assert_eq!(owner(&linked), Some(design.id));
        assert_eq!(owner(&loose), None);
        let visible = db.assets(AssetScope::Design(&note.id)).expect("list assets");
        assert_eq!(visible.into_iter().map(|row| row.0).collect::<Vec<_>>(), [loose]);
        assert!(matches!(
            db.create_asset(Some("missing"), "scoped.png", "image/png", b"i"),
            Err(DbError::NotFound { .. }),
        ));
    }

}

#[cfg(test)]
mod comment_tests {
    use super::*;
    use comments::{Anchor, NewComment, Status};

    #[test]
    fn comment_migration_keeps_legacy_ids_replies_and_resolution_without_resurrecting_deletions() {
        let db = Db::in_memory().expect("database");
        let d = db.create("Old reviews").expect("design");
        db.conn.execute("DELETE FROM comment_migration", []).expect("remove migration marker");
        db.conn.execute("DROP TRIGGER legacy_comment_inserted", []).expect("simulate old writer before upgrade");
        db.conn.execute(
            "INSERT INTO design_comment VALUES ('legacy', ?1, ?2, 'node', 'Card', 'Move the icon', 'user', 42, 12, 42)",
            params![d.id, LOCAL_USER],
        ).expect("record from older release");
        comments::migrate(&db.conn).expect("migrate old review");
        let c = db.comment(&d.id, "legacy").expect("migrated thread");
        assert_eq!(c.messages.len(), 1);
        assert_eq!(c.body, "Move the icon");
        assert_eq!(c.resolved_at, Some(42));
        assert!(matches!(c.anchor, Anchor::Node { node_id, .. } if node_id == "node"));
        db.delete_comment(&d.id, "legacy").expect("delete thread");
        comments::migrate(&db.conn).expect("reopen database");
        assert!(db.comments(&d.id).expect("list threads").is_empty());
        let activity = db.comment_activity(&d.id, "legacy").expect("activity survives comment deletion");
        assert_eq!(activity[0].event["kind"], "deleted");
        assert_eq!(activity[1].event["kind"], "posted");
        db.conn.execute(
            "INSERT INTO design_comment VALUES ('still-open', ?1, ?2, 'node', 'Card', 'Check comment bridging', 'user', NULL, 80, 80)",
            params![d.id, LOCAL_USER],
        ).expect("old app posts after upgrade");
        db.conn.execute("UPDATE design_comment SET resolved_at = 90, updated_at = 90 WHERE id = 'still-open'", []).expect("old app resolves");
        assert_eq!(db.comment(&d.id, "still-open").expect("new thread").resolved_at, Some(90));
        db.set_archived(&d.id, true).expect("archive design");
        db.delete(&d.id).expect("delete archived design and its activity");
        assert!(db.comment_activity(&d.id, "legacy").expect("query deleted design").is_empty());
    }

    #[test]
    fn comment_assignment_is_atomic_and_claims_are_exclusive() {
        let db = Db::in_memory().expect("database");
        let d = db.create("Review").expect("design");
        let c = db.create_comment_thread(&d.id, NewComment {
            anchor: Anchor::Canvas { page_id: None, at: [10.0, 20.0] },
            label: "Canvas", body: "Add a footer", author: "user", assign: None, markup: Vec::new(),
        }).expect("thread");
        assert!(db.assign_comments(&d.id, &[&c.id, "missing"], "codex").is_err());
        assert_eq!(db.comment(&d.id, &c.id).expect("rolled back thread").status, Status::Open);
        db.assign_comments(&d.id, &[&c.id], "codex").expect("assign");
        assert!(db.claim_comment(&d.id, &c.id, "Claude", "other", "Claude", 30000).is_err());
        db.claim_comment(&d.id, &c.id, "Codex", "one", "Codex", 30000).expect("claim");
        assert!(db.claim_comment(&d.id, &c.id, "Codex", "two", "Codex 2", 30000).is_err());
        db.claim_comment(&d.id, &c.id, "Codex", "one", "Codex", 30000).expect("renew lease");
        db.reply_to_comment(&d.id, &c.id, "Codex", "Working on a draft").expect("reply");
        assert_eq!(db.comment(&d.id, &c.id).expect("thread").messages.len(), 2);
        let activity = db.comment_activity(&d.id, &c.id).expect("comment activity");
        assert_eq!(activity.iter().filter(|entry| entry.event["current"]["kind"] == "working").count(), 1, "renewing a claim does not clutter the activity log");
    }
}
