//! Project folders. Main of each linked design mirrors `designs/<name>/`, and
//! the files win when both sides changed. See docs/projects.md.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{ErrorKind, Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use rusqlite::{OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use sheet_model::{Document, assets};

use super::snapshot::{self, FORMAT, MAX_BYTES, Snapshot, asset_path, digest, file_bytes, image_bytes, image_digest, image_entry, media_type};
use super::{Result, error, safe_key, same};
use crate::{Db, DesignHead, DesignSummary, LOCAL_USER, Listing, now_ms, sql};

mod worker;
pub use worker::SyncWorker;

pub const FOLDER: &str = "designs";
pub(super) const JSON: [&str; 4] = ["document.json", "styles.json", "components.json", "instances.json"];

/// Relative path to content digest, for every file Sheet reads in one design.
type Files = BTreeMap<String, String>;

pub(crate) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS project (
    user_id TEXT NOT NULL, root TEXT NOT NULL, opened_at INTEGER NOT NULL, current INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (user_id, root)
);
CREATE TABLE IF NOT EXISTS project_design (
    design_id TEXT NOT NULL, user_id TEXT NOT NULL, root TEXT NOT NULL, folder TEXT, name TEXT NOT NULL DEFAULT '',
    revision INTEGER, files TEXT NOT NULL DEFAULT '{}', pending TEXT, missing INTEGER NOT NULL DEFAULT 0, error TEXT,
    PRIMARY KEY (design_id, user_id), UNIQUE (user_id, root, folder),
    FOREIGN KEY (design_id, user_id) REFERENCES design(id, user_id) ON DELETE CASCADE
);
-- The manifest and pending write may span many pages. Compare revisions
-- and names without visiting either of those payloads.
CREATE INDEX IF NOT EXISTS project_head_idx ON project_design(user_id, design_id, missing, revision, name);
"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub root: PathBuf,
    pub current: bool,
}

impl Project {
    pub fn name(&self) -> String {
        self.root.file_name().map_or_else(|| self.root.display().to_string(), |n| n.to_string_lossy().into_owned())
    }
}

/// Where a design's files are and what keeps them from syncing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesignFiles {
    pub root: PathBuf,
    /// `None` until the first write names the folder.
    pub folder: Option<String>,
    pub missing: bool,
    pub error: Option<String>,
}

impl DesignFiles {
    /// The folder as people read it, from the project's name down.
    pub fn place(&self) -> Option<String> {
        let project = Project { root: self.root.clone(), current: false }.name();
        self.folder.as_ref().map(|f| format!("{project}/{FOLDER}/{f}"))
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.folder.as_ref().map(|f| self.root.join(FOLDER).join(f))
    }

    /// Whether [`Db::conflict`] can offer both sides.
    pub fn conflicted(&self) -> bool {
        self.error.as_deref() == Some(snapshot::CONFLICT)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Only designs edited since their last sync.
    Edits,
    /// Also look for changed, added, renamed and removed folders.
    Everything,
}

struct Link {
    id: String,
    root: PathBuf,
    folder: Option<String>,
    name: String,
    revision: Option<i64>,
    files: Files,
    pending: Option<Files>,
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> crate::DbError {
    let path = path.display().to_string();
    move |e| error(format!("Could not access {path} ({e}). Check permissions and free space. The design is safe in your library."))
}

fn utf8(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| error("Choose a project folder with a UTF-8 path."))
}

fn is_dir(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

fn is_file(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_file())
}

/// Whether `dir` has a file at `path`, and not through a linked folder.
fn has_file(dir: &Path, path: &str) -> bool {
    let file = dir.join(path);
    file.parent().is_some_and(is_dir) && is_file(&file)
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.len() > 80 {
        out.pop();
    }
    let out = out.trim_end_matches('-');
    let device = matches!(out, "con" | "prn" | "aux" | "nul") || (out.len() == 4 && (out.starts_with("com") || out.starts_with("lpt")));
    match out {
        "" => "design".into(),
        _ if device => format!("{out}-design"),
        _ => out.into(),
    }
}

pub(super) fn git_dir(root: &Path) -> Option<PathBuf> {
    let marker = root.ancestors().map(|p| p.join(".git")).find(|p| p.exists())?;
    if marker.is_dir() {
        return Some(marker);
    }
    let text = fs::read_to_string(&marker).ok()?;
    Some(marker.with_file_name("").join(text.trim().strip_prefix("gitdir: ")?))
}

/// Another tool is moving files under us while it holds the index lock.
fn git_busy(root: &Path) -> bool {
    let Some(dir) = git_dir(root) else { return false };
    // A crashed Git leaves its lock behind. Do not wait on that forever.
    fs::metadata(dir.join("index.lock"))
        .and_then(|m| m.modified())
        .is_ok_and(|at| SystemTime::now().duration_since(at).unwrap_or_default() < Duration::from_secs(60))
}

fn hash_file(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path).map_err(io(path))?.take(Db::MAX_ASSET_BYTES as u64 + 1), &mut hash).map_err(io(path))?;
    Ok(format!("{:x}", hash.finalize()))
}

impl Link {
    /// Whether `disk` is what Sheet last wrote, or part of a write that was cut short.
    fn wrote(&self, disk: &Files) -> bool {
        *disk == self.files || self.pending.as_ref().is_some_and(|p| interrupted(disk, &self.files, p))
    }
}

/// Unknown files, dotfiles and images `document.json` does not list are the user's.
fn scan(dir: &Path) -> Result<Option<Files>> {
    if !is_dir(dir) {
        return Ok(None);
    }
    let mut files = Files::new();
    for name in JSON {
        if is_file(&dir.join(name)) {
            files.insert(name.into(), hash_file(&dir.join(name))?);
        }
    }
    let frames = dir.join("frames");
    if is_dir(&frames) {
        for entry in fs::read_dir(&frames).map_err(io(&frames))? {
            let entry = entry.map_err(io(&frames))?;
            let Ok(name) = entry.file_name().into_string() else { continue };
            if !name.starts_with('.') && name.ends_with(".json") && is_file(&entry.path()) {
                files.insert(format!("frames/{name}"), hash_file(&entry.path())?);
            }
        }
    }
    let header: Option<serde_json::Value> = fs::read(dir.join(JSON[0])).ok().and_then(|b| serde_json::from_slice(&b).ok());
    if let Some(listed) = header.as_ref().and_then(|h| h.get("assets")).and_then(|a| a.as_object())
        && is_dir(&dir.join("assets"))
    {
        for (id, entry) in listed {
            if let Some(entry) = entry.as_str()
                && let Ok(path) = asset_path(id, entry)
                && !files.contains_key(&path)
                && is_file(&dir.join(&path))
            {
                files.insert(path.clone(), hash_file(&dir.join(&path))?);
            }
        }
    }
    // Git keeps no empty directories, so a leftover empty folder is a removed design.
    Ok((!files.is_empty()).then_some(files))
}

/// The version of the files in `dir`, or the current one where there are none.
pub(super) fn written_format(dir: &Path) -> Result<u32> {
    let path = dir.join(JSON[0]);
    if !is_file(&path) {
        return Ok(FORMAT);
    }
    let bytes = fs::read(&path).map_err(io(&path))?;
    let format = match serde_json::from_slice::<serde_json::Value>(&bytes) {
        Ok(header) => header.get("format").and_then(serde_json::Value::as_u64),
        // Both versions can be there, between conflict markers.
        Err(_) => String::from_utf8_lossy(&bytes).lines().filter_map(|l| l.strip_prefix("  \"format\": ")?.trim_end_matches(',').parse().ok()).max(),
    };
    format.and_then(|f| u32::try_from(f).ok()).filter(|f| (1..=FORMAT).contains(f)).ok_or_else(|| error("Unrecognized version in document.json. Update Sheet."))
}

fn header_id(dir: &Path) -> Option<String> {
    let path = dir.join(JSON[0]);
    if !is_file(&path) {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let id = match serde_json::from_slice::<serde_json::Value>(&bytes) {
        Ok(header) => header.get("id")?.as_str()?.to_owned(),
        // Between conflict markers the ID still has its own line, two spaces in.
        Err(_) => std::str::from_utf8(&bytes).ok()?.lines().find_map(|l| l.strip_prefix("  \"id\": \"")?.split_once('"'))?.0.to_owned(),
    };
    (safe_key(&id) && id.starts_with("design_")).then_some(id)
}

fn folders(root: &Path) -> Result<Vec<String>> {
    let parent = root.join(FOLDER);
    if !is_dir(&parent) {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(&parent).map_err(io(&parent))? {
        let entry = entry.map_err(io(&parent))?;
        if let Ok(name) = entry.file_name().into_string()
            && !name.starts_with('.')
            && is_dir(&entry.path())
        {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// Whether each file is still the last synced one or the one we were writing.
fn interrupted(disk: &Files, base: &Files, pending: &Files) -> bool {
    let paths: BTreeSet<_> = disk.keys().chain(base.keys()).chain(pending.keys()).collect();
    paths.into_iter().all(|p| disk.get(p) == base.get(p) || disk.get(p) == pending.get(p))
}

fn remove_files<'a>(dir: &Path, files: impl Iterator<Item = &'a String>) -> Result<()> {
    for path in files {
        fs::remove_file(dir.join(path)).map_err(io(dir))?;
    }
    // Only empty folders go; anything the user added keeps them.
    for folder in [dir.join("frames"), dir.join("assets"), dir.to_owned()] {
        let _ = fs::remove_dir(folder);
    }
    Ok(())
}

fn replace_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or_else(|| error("Invalid design path."))?;
    fs::create_dir_all(parent).map_err(io(parent))?;
    if !is_dir(parent) {
        return Err(error(format!("{} must be a real folder, not a link.", parent.display())));
    }
    let mut file = tempfile::Builder::new().prefix(".sheet-tmp-").tempfile_in(parent).map_err(io(path))?;
    file.write_all(bytes).map_err(io(path))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file().set_permissions(fs::Permissions::from_mode(0o644)).map_err(io(path))?;
    }
    file.persist(path).map_err(|e| io(path)(e.error))?;
    Ok(())
}

impl Db {
    /// Matches an exact stored project root first, then its canonical path so symlinked aliases
    /// (such as `/var` on macOS) match `open_project` without redirecting a stored root that was
    /// later replaced by a symlink to another open project.
    fn resolve_project_root(&self, root: &Path) -> Result<PathBuf> {
        let projects = self.projects()?;
        if projects.iter().any(|p| p.root == root) {
            return Ok(root.to_path_buf());
        }
        if let Ok(canonical) = root.canonicalize()
            && projects.iter().any(|p| p.root == canonical)
        {
            return Ok(canonical);
        }
        Ok(root.to_path_buf())
    }
    /// One sync at a time across the app, `sheet-mcp` and the CLI.
    pub(super) fn project_lock(&self) -> Result<Option<fs::File>> {
        let Some(path) = self.database_path().map(|p| p.with_file_name("projects.lock")) else { return Ok(None) };
        let file = fs::File::options().create(true).truncate(false).write(true).open(&path).map_err(io(&path))?;
        file.lock().map_err(io(&path))?;
        Ok(Some(file))
    }

    /// Open projects, most recent first.
    pub fn projects(&self) -> Result<Vec<Project>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT root, current FROM project WHERE user_id = ?1 ORDER BY opened_at DESC, rowid DESC")
            .map_err(sql("list projects"))?;
        stmt.query_map([LOCAL_USER], |r| Ok(Project { root: PathBuf::from(r.get::<_, String>(0)?), current: r.get(1)? }))
            .and_then(Iterator::collect)
            .map_err(sql("read projects"))
    }

    /// Where new designs go. `None` keeps them in the library only.
    pub fn current_project(&self) -> Result<Option<Project>> {
        Ok(self.projects()?.into_iter().find(|p| p.current))
    }

    pub fn set_current_project(&self, root: Option<&Path>) -> Result<()> {
        let root = root.map(|r| self.resolve_project_root(r)).transpose()?;
        let root = root.as_deref().map(utf8).transpose()?;
        self.conn
            .execute("UPDATE project SET current = (root IS ?2) WHERE user_id = ?1", params![LOCAL_USER, root])
            .map_err(sql("choose project"))?;
        self.signal_if_committed();
        Ok(())
    }

    /// Opens a folder as the current project and loads the designs in it.
    pub fn open_project(&self, folder: &Path) -> Result<Project> {
        let mut root = folder.canonicalize().map_err(io(folder))?;
        if root.ancestors().nth(1).is_some_and(|p| p.file_name().is_some_and(|n| n == FOLDER)) && header_id(&root).is_some() {
            root.pop();
        }
        if root.file_name().is_some_and(|n| n == FOLDER) {
            root.pop();
        }
        if !is_dir(&root) {
            return Err(error("Choose a project folder."));
        }
        {
            let _lock = self.project_lock()?;
            self.conn
                .execute(
                    "INSERT INTO project (user_id, root, opened_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT (user_id, root) DO UPDATE SET opened_at = excluded.opened_at",
                    params![LOCAL_USER, utf8(&root)?, now_ms()],
                )
                .map_err(sql("open project"))?;
            self.set_current_project(Some(&root))?;
            self.discover(&root, true)?;
        }
        self.sync_projects(Scope::Everything)?;
        Ok(Project { root, current: true })
    }

    /// Stops syncing a project. Its files and the library's copies both stay.
    pub fn close_project(&self, root: &Path) -> Result<()> {
        self.sync_projects(Scope::Edits)?;
        let _lock = self.project_lock()?;
        let root = self.resolve_project_root(root)?;
        let root = utf8(&root)?;
        let tx = self.conn.unchecked_transaction().map_err(sql("begin closing project"))?;
        tx.execute("DELETE FROM project_design WHERE user_id = ?1 AND root = ?2", params![LOCAL_USER, root]).map_err(sql("unlink designs"))?;
        tx.execute("DELETE FROM project WHERE user_id = ?1 AND root = ?2", params![LOCAL_USER, root]).map_err(sql("close project"))?;
        tx.commit().map_err(sql("commit closing project"))?;
        self.shared.signal();
        Ok(())
    }

    pub fn create_in_project(&self, name: &str, root: Option<&Path>) -> Result<DesignSummary> {
        self.create_in_project_as(sheet_model::new_id("design"), name, root)
    }

    pub fn create_in_project_as(&self, id: String, name: &str, root: Option<&Path>) -> Result<DesignSummary> {
        let Some(root) = root else { return self.create_as(id, name) };
        let tx = self.conn.unchecked_transaction().map_err(sql("begin project design"))?;
        let design = self.create_as(id, name)?;
        self.link_project(&design.id, root)?;
        tx.commit().map_err(sql("commit project design"))?;
        self.shared.signal();
        Ok(design)
    }

    /// Moves a library design into a project. The next sync writes its files.
    pub fn add_to_project(&self, id: &str, root: &Path) -> Result<()> {
        let _lock = self.project_lock()?;
        if self.design_files(id)?.is_some() {
            return Err(error("This design already belongs to a project."));
        }
        self.link_project(id, root)?;
        self.signal_if_committed();
        Ok(())
    }

    pub(crate) fn link_project(&self, id: &str, root: &Path) -> Result<()> {
        let root = self.resolve_project_root(root)?;
        if !self.projects()?.iter().any(|p| p.root == root) {
            return Err(error(format!("Open {} as a project in Sheet first.", root.display())));
        }
        self.conn
            .execute("INSERT INTO project_design (design_id, user_id, root) VALUES (?1, ?2, ?3)", params![id, LOCAL_USER, utf8(&root)?])
            .map_err(sql("link design to project"))?;
        Ok(())
    }

    pub fn design_files(&self, id: &str) -> Result<Option<DesignFiles>> {
        self.conn
            .prepare_cached("SELECT root, folder, missing, error FROM project_design WHERE design_id = ?1 AND user_id = ?2")
            .and_then(|mut stmt| {
                stmt.query_row([id, LOCAL_USER], |r| {
                    Ok(DesignFiles { root: PathBuf::from(r.get::<_, String>(0)?), folder: r.get(1)?, missing: r.get(2)?, error: r.get(3)? })
                })
                .optional()
            })
            .map_err(sql("read design files"))
    }

    /// The current project's designs, or the library's when none is chosen. The library
    /// also keeps designs their project doesn't have on this branch.
    pub fn project_heads(&self) -> Result<Vec<DesignHead>> {
        if let Some(project) = self.current_project()? {
            return self.heads_in(Some(&project.root));
        }
        self.heads(None, "missing = 0")
    }

    /// The project name of every design that is in one.
    pub fn project_names(&self) -> Result<HashMap<String, String>> {
        let mut stmt = self.conn.prepare_cached("SELECT design_id, root FROM project_design WHERE user_id = ?1").map_err(sql("list design projects"))?;
        stmt.query_map([LOCAL_USER], |r| Ok((r.get(0)?, Project { root: PathBuf::from(r.get::<_, String>(1)?), current: false }.name())))
            .and_then(Iterator::collect)
            .map_err(sql("read design projects"))
    }

    /// The designs in the project at `root`, or the ones outside every project.
    pub fn heads_in(&self, root: Option<&Path>) -> Result<Vec<DesignHead>> {
        self.heads(root, if root.is_some() { "missing = 0" } else { "1" })
    }

    /// Designs with a `project_design` row matching `filter`, or without one when `root` is `None`.
    fn heads(&self, root: Option<&Path>, filter: &'static str) -> Result<Vec<DesignHead>> {
        let root = root.map(|r| self.resolve_project_root(r)).transpose()?;
        let mut stmt = self
            .conn
            .prepare_cached(&format!("SELECT design_id FROM project_design WHERE user_id = ?1 AND (?2 IS NULL OR root = ?2) AND {filter}"))
            .map_err(sql("list project designs"))?;
        let ids: BTreeSet<String> = stmt
            .query_map(params![LOCAL_USER, root.as_deref().map(utf8).transpose()?], |r| r.get(0))
            .and_then(Iterator::collect)
            .map_err(sql("read project designs"))?;
        let mut heads = self.design_heads(Listing::Active)?;
        heads.retain(|h| ids.contains(&h.id) == root.is_some());
        Ok(heads)
    }

    /// Writes a design's files again after they were removed from the project.
    pub fn restore_design_files(&self, id: &str) -> Result<()> {
        {
            let _lock = self.project_lock()?;
            self.conn
                .execute(
                    "UPDATE project_design SET folder = NULL, revision = NULL, files = '{}', pending = NULL, missing = 0, error = NULL
                     WHERE design_id = ?1 AND user_id = ?2 AND missing = 1",
                    [id, LOCAL_USER],
                )
                .map_err(sql("restore design files"))?;
        }
        self.sync_projects(Scope::Edits).map(|_| ())
    }

    /// Deletes a design for good, with the files Sheet wrote for it. Anything else in the
    /// folder stays. Files that changed since the last sync refuse the deletion: kept, they
    /// would bring the design back; removed, they would take work Sheet never saw.
    pub fn delete_with_files(&self, id: &str) -> Result<()> {
        let _lock = self.project_lock()?;
        let link = self.link(id, false)?;
        let mut synced = None;
        if let Some(link) = &link
            && let Some(folder) = &link.folder
        {
            let dir = link.root.join(FOLDER).join(folder);
            if let Some(disk) = scan(&dir)? {
                if !link.wrote(&disk) {
                    return Err(error(format!("The files in {FOLDER}/{folder} changed outside Sheet, so nothing was deleted. Open the design to load them, or remove that folder, then delete it again.")));
                }
                synced = Some((dir, disk));
            }
        }
        self.delete_confirmed(id)?;
        synced.map_or(Ok(()), |(dir, disk)| remove_files(&dir, disk.keys()))
    }

    /// Read one manifest at a time. Explicit operations (including deletion)
    /// can address archived designs. A sync pass only visits active designs.
    fn link(&self, id: &str, active_only: bool) -> Result<Option<Link>> {
        self.conn.prepare_cached(
            "SELECT p.root, p.folder, p.name, p.revision, p.files, p.pending FROM project_design p
             JOIN design d INDEXED BY design_head_idx ON d.id = p.design_id AND d.user_id = p.user_id
             WHERE p.user_id = ?1 AND p.design_id = ?2 AND (NOT ?3 OR d.archived_at IS NULL)",
        ).and_then(|mut stmt| stmt.query_row(params![LOCAL_USER, id, active_only], |r| {
            Ok(Link {
                id: id.into(),
                root: PathBuf::from(r.get::<_, String>(0)?),
                folder: r.get(1)?,
                name: r.get(2)?,
                revision: r.get(3)?,
                files: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
                pending: r.get::<_, Option<String>>(5)?.and_then(|p| serde_json::from_str(&p).ok()),
            })
        }).optional()).map_err(sql("load project link"))
    }

    fn save_link(&self, link: &Link) -> Result<()> {
        let json = |files: &Files| serde_json::to_string(files).map_err(error);
        self.conn
            .execute(
                "UPDATE project_design SET folder = ?3, name = ?4, revision = ?5, files = ?6, pending = ?7, missing = 0, error = NULL
                 WHERE design_id = ?1 AND user_id = ?2",
                params![link.id, LOCAL_USER, link.folder, link.name, link.revision, json(&link.files)?, link.pending.as_ref().map(json).transpose()?],
            )
            .map_err(sql("track design files"))?;
        self.signal_if_committed();
        Ok(())
    }

    fn report(&self, id: &str, missing: bool, message: Option<&str>) -> Result<()> {
        let changed = self
            .conn
            .execute(
                "UPDATE project_design SET missing = ?3, error = ?4 WHERE design_id = ?1 AND user_id = ?2 AND (missing <> ?3 OR error IS NOT ?4)",
                params![id, LOCAL_USER, missing, message],
            )
            .map_err(sql("track sync status"))?;
        if changed > 0 {
            self.signal_if_committed();
        }
        Ok(())
    }

    /// Designs with edits or a rename their files do not have yet.
    pub(super) fn edited(&self) -> Result<Vec<String>> {
        self.sync_ids(Scope::Edits)
    }

    fn sync_ids(&self, scope: Scope) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT p.design_id FROM project_design p INDEXED BY project_head_idx
             JOIN design d INDEXED BY design_head_idx ON d.id = p.design_id AND d.user_id = p.user_id
             WHERE p.user_id = ?1 AND d.archived_at IS NULL
               AND (?2 OR (p.missing = 0 AND (p.revision IS NOT d.revision OR p.name <> d.name)))
             ORDER BY p.design_id",
        )
            .map_err(sql("find edited designs"))?;
        stmt.query_map(params![LOCAL_USER, scope == Scope::Everything], |r| r.get(0)).and_then(Iterator::collect).map_err(sql("read edited designs"))
    }

    /// Brings files and library together. Returns `true` when something is
    /// mid-change and another pass is needed soon.
    pub fn sync_projects(&self, scope: Scope) -> Result<bool> {
        if scope == Scope::Edits && self.edited()?.is_empty() {
            return Ok(false);
        }
        let _lock = self.project_lock()?;
        let mut again = false;
        let mut busy = BTreeMap::new();
        for project in self.projects()? {
            let waiting = git_busy(&project.root);
            again |= waiting;
            if scope == Scope::Everything && !waiting && is_dir(&project.root) {
                self.discover(&project.root, false)?;
            }
            busy.insert(project.root, waiting);
        }
        // Recheck after taking the lock. Keep SQLite statements out of the
        // file I/O and avoid decoding unrelated manifests on a single edit.
        for id in self.sync_ids(scope)? {
            let Some(link) = self.link(&id, true)? else { continue };
            if busy.get(&link.root) != Some(&false) { continue; }
            match self.sync_design(link) {
                Ok(retry) => again |= retry,
                Err(e) if e.is_busy() => again = true,
                // One unreadable design must not hold up the others.
                Err(e) => self.report(&id, false, Some(&e.to_string()))?,
            }
        }
        Ok(again)
    }

    /// Links folders the library has not seen, and follows renamed ones.
    fn discover(&self, root: &Path, opening: bool) -> Result<()> {
        let utf8_root = utf8(root)?;
        let mut known: BTreeSet<String> = self.conn.prepare_cached(
            "SELECT p.folder FROM project_design p
             JOIN design d INDEXED BY design_head_idx ON d.id = p.design_id AND d.user_id = p.user_id
             WHERE p.user_id = ?1 AND p.root = ?2 AND p.folder IS NOT NULL AND d.archived_at IS NULL",
        ).and_then(|mut stmt| stmt.query_map([LOCAL_USER, utf8_root], |r| r.get(0))?.collect())
            .map_err(sql("list known design folders"))?;
        let mut pending: std::collections::VecDeque<_> = folders(root)?.into();
        while let Some(folder) = pending.pop_front() {
            if known.contains(&folder) { continue; }
            let dir = root.join(FOLDER).join(&folder);
            let Some(id) = header_id(&dir) else { continue };
            if let Some(mut link) = self.link(&id, true)? {
                let here = link.folder.as_ref().is_some_and(|f| header_id(&link.root.join(FOLDER).join(f)).as_deref() == Some(&id));
                if link.root == root && here {
                    eprintln!("Sheet skipped {}: it copies the design in {}. Duplicate designs from Sheet.", dir.display(), link.folder.as_deref().unwrap_or_default());
                    continue;
                }
                if link.root != root && here && !opening {
                    continue;
                }
                if link.root != root {
                    // Another checkout of the same design: keep a copy of its unsynced edits.
                    self.keep_edits(&link)?;
                    link.root = root.to_owned();
                    link.files = Files::new();
                    link.revision = None;
                    link.pending = None;
                } else if let Some(old) = link.folder.take() {
                    // Another design may be in the folder this one left. Look
                    // again if the pass already went by it.
                    known.remove(&old);
                    if !pending.contains(&old) { pending.push_back(old); }
                }
                link.folder = Some(folder);
                self.conn
                    .execute("UPDATE project_design SET root = ?3 WHERE design_id = ?1 AND user_id = ?2", params![id, LOCAL_USER, utf8(root)?])
                    .map_err(sql("follow moved design"))?;
                self.save_link(&link)?;
                continue;
            }
            let link = Link { id, root: root.to_owned(), folder: Some(folder), name: String::new(), revision: None, files: Files::new(), pending: None };
            if let Err(e) = self.adopt(&link, opening) {
                if e.is_busy() {
                    return Err(e);
                }
                eprintln!("Sheet could not load {}: {e}", dir.display());
            }
        }
        Ok(())
    }

    /// Links a design the library may already hold, archived or not.
    fn adopt(&self, link: &Link, opening: bool) -> Result<()> {
        let archived: Option<bool> = self
            .conn
            .query_row("SELECT archived_at IS NOT NULL FROM design WHERE id = ?1 AND user_id = ?2", [&link.id, LOCAL_USER], |r| r.get(0))
            .optional()
            .map_err(sql("look up project design"))?;
        if archived == Some(true) && !opening {
            return Ok(());
        }
        let dir = link.root.join(FOLDER).join(link.folder.as_deref().unwrap_or_default());
        let (doc, conflicted) = match read(&dir) {
            Ok((doc, ..)) => (doc, false),
            // Show the checked-out branch's version until the conflict is resolved.
            Err(e) if e.to_string() == snapshot::CONFLICT => match super::conflict::find(&link.root, "HEAD", link.folder.as_deref().unwrap_or_default(), &link.id)? {
                Some((_, ours)) => (ours.document, true),
                None => return Err(e),
            },
            Err(e) => return Err(e),
        };
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(sql("begin loading design"))?;
        if archived.is_none() {
            let now = now_ms();
            // Revision 0 is the blank design; the files arrive as its first edit.
            let first = if conflicted { doc.clone() } else { Document::empty(link.id.clone(), doc.name.clone(), now as f64) };
            tx.execute(
                "INSERT INTO design (id, user_id, name, shapes, pages, canvas_version, canvas_document, revision, created_at, updated_at)
                 VALUES (?1, ?2, ?3, '[]', '[]', 3, ?4, 0, ?5, ?5)",
                params![link.id, LOCAL_USER, doc.name, first.to_json(), now],
            )
            .map_err(sql("add project design"))?;
        } else if archived == Some(true) {
            self.set_archived(&link.id, false)?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO project_design (design_id, user_id, root, folder, name) VALUES (?1, ?2, ?3, ?4, '')",
            params![link.id, LOCAL_USER, utf8(&link.root)?, link.folder],
        )
        .map_err(sql("link project design"))?;
        tx.commit().map_err(sql("commit project design"))?;
        Ok(())
    }

    fn sync_design(&self, link: Link) -> Result<bool> {
        if !is_dir(&link.root) {
            self.report(&link.id, false, Some("The project folder is missing. Reconnect its disk or open it from its new location."))?;
            return Ok(false);
        }
        let Some(folder) = &link.folder else { return self.write_design(link, Files::new(), None) };
        let Some(disk) = scan(&link.root.join(FOLDER).join(folder))? else {
            // Keep the library's copy: another branch may still have these files.
            self.report(&link.id, true, None)?;
            return Ok(false);
        };
        if !link.wrote(&disk) {
            return self.load_design(link, disk);
        }
        let (revision, name) = self.design_version(&link.id)?;
        if link.revision == Some(revision) && link.name == name && disk == link.files && link.pending.is_none() {
            self.report(&link.id, false, None)?;
            return Ok(false);
        }
        self.write_design(link, disk, None)
    }

    /// Writes in the version the folder has unless `format` names one.
    fn write_design(&self, mut link: Link, mut disk: Files, format: Option<u32>) -> Result<bool> {
        let (summary, doc) = self.current_design(&link.id)?;
        // A tab opened and closed untouched should leave nothing in the project.
        if link.folder.is_none() && summary.revision == 0 && summary.name == "Untitled" {
            return Ok(false);
        }
        snapshot::validate(&doc)?;
        let parent = link.root.join(FOLDER);
        fs::create_dir_all(&parent).map_err(io(&parent))?;
        if !is_dir(&parent) {
            return Err(error(format!("{} must be a real folder, not a link.", parent.display())));
        }
        if link.folder.is_none() || (link.name != summary.name && slug(&link.name) != slug(&summary.name)) {
            let next = self.free_folder(&link, &summary.name)?;
            if let Some(previous) = &link.folder {
                fs::rename(parent.join(previous), parent.join(&next)).map_err(io(&parent))?;
            }
            // A stop here is safe: discovery follows the design's ID to its folder.
            link.folder = Some(next);
        }
        let dir = parent.join(link.folder.as_deref().unwrap_or_default());
        let format = format.map_or_else(|| written_format(&dir), Ok)?;

        let mut entries = BTreeMap::new();
        let mut next = Files::new();
        let mut contents = Vec::new();
        for id in assets::references(&doc) {
            let missing = || error(format!("Image {id} is missing from the library. Replace it to sync this design."));
            let media = self.asset_type(&id)?.ok_or_else(missing)?;
            let hash = self.file_digest(format, &id, &media)?.ok_or_else(missing)?;
            let entry = image_entry(format, &media, &hash);
            let path = asset_path(&id, &entry)?;
            entries.insert(id.to_string(), entry);
            // Restoring a commit can bring back other bytes under the same ID.
            if disk.get(&path) != Some(&hash) && !next.contains_key(&path) {
                let bytes = self.asset_bytes(&id)?.ok_or_else(missing)?.1;
                if format > 1 && snapshot::is_lfs_pointer(&bytes) {
                    return Err(error(format!("Image {id} was read before Git LFS fetched it. Replace it to sync this design.")));
                }
                contents.push((path.clone(), file_bytes(format, &media, bytes)));
            }
            next.insert(path, hash);
        }
        let mut documents = Vec::new();
        snapshot::write_document(&doc, format, entries, |path, bytes| {
            let hash = digest(bytes);
            if disk.get(path) != Some(&hash) {
                documents.push((path.to_owned(), bytes.to_vec()));
            }
            next.insert(path.into(), hash);
            Ok(())
        })?;
        // The header goes last: it is what makes new images part of the design.
        documents.sort_by_key(|(path, _)| path == JSON[0]);
        contents.append(&mut documents);

        // An image the header no longer lists is still there when a write was cut short.
        for (path, hash) in link.files.iter().chain(link.pending.iter().flatten()) {
            if !next.contains_key(path) && !disk.contains_key(path) && has_file(&dir, path) && hash_file(&dir.join(path))? == *hash {
                disk.insert(path.clone(), hash.clone());
            }
        }
        let stale: Vec<_> = disk.keys().filter(|p| !next.contains_key(*p)).cloned().collect();
        if !contents.is_empty() || !stale.is_empty() {
            link.pending = Some(next.clone());
            self.save_link(&link)?;
            for path in contents.iter().map(|(p, _)| p).chain(&stale) {
                let file = dir.join(path);
                let now = if is_file(&file) { Some(hash_file(&file)?) } else { None };
                if !disk.contains_key(path) {
                    // An image can wait on disk before the header lists it.
                    if now.as_ref() != next.get(path) && file.symlink_metadata().is_ok() {
                        return Err(error(format!("Sheet did not write {path} and needs that name. Move it out of the design's folder.")));
                    }
                } else if now.as_ref() != disk.get(path) {
                    return Ok(true);
                }
            }
            for (path, bytes) in &contents {
                replace_file(&dir.join(path), bytes)?;
            }
            for path in &stale {
                fs::remove_file(dir.join(path)).map_err(io(&dir))?;
            }
        }
        link.files = next;
        link.pending = None;
        link.name = summary.name;
        link.revision = Some(summary.revision);
        self.save_link(&link)?;
        Ok(false)
    }

    fn free_folder(&self, link: &Link, name: &str) -> Result<String> {
        let parent = link.root.join(FOLDER);
        let base = slug(name);
        let taken: BTreeSet<_> = self.folders_in_use(link)?;
        (1..1000)
            .map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") })
            .find(|f| !taken.contains(f) && parent.join(f).symlink_metadata().is_err_and(|e| e.kind() == ErrorKind::NotFound))
            .ok_or_else(|| error(format!("Too many designs are named {name}. Rename this one.")))
    }

    fn folders_in_use(&self, link: &Link) -> Result<BTreeSet<String>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT folder FROM project_design WHERE user_id = ?1 AND root = ?2 AND design_id <> ?3 AND folder IS NOT NULL")
            .map_err(sql("list design folders"))?;
        stmt.query_map(params![LOCAL_USER, utf8(&link.root)?, link.id], |r| r.get(0))
            .and_then(Iterator::collect)
            .map_err(sql("read design folders"))
    }

    /// Whether the library has edits the files never received.
    pub(super) fn unwritten(&self, id: &str) -> Result<bool> {
        let Some(link) = self.link(id, false)? else { return Ok(false) };
        Ok(self.revision(id)?.is_some_and(|r| r > 0 && link.revision != Some(r)))
    }

    /// Puts a design aside in the library, outside any project. Git never had
    /// these edits, so this is the only copy. Returns its name.
    pub(super) fn keep_copy(&self, id: &str) -> Result<Option<String>> {
        let (summary, doc) = self.current_design(id)?;
        if summary.revision == 0 {
            return Ok(None);
        }
        let copy = self.create(&format!("{} (unsaved edits)", summary.name))?;
        let doc = Document { id: copy.id.clone(), name: copy.name.clone(), ..(*doc).clone() };
        self.save(&copy.id, &doc, 0)?;
        Ok(Some(copy.name))
    }

    fn keep_edits(&self, link: &Link) -> Result<()> {
        if link.revision != self.revision(&link.id)? {
            self.keep_copy(&link.id)?;
        }
        Ok(())
    }

    /// Whether the library holds this image.
    pub(super) fn has_asset(&self, id: &str, mime: &str, bytes: &[u8]) -> Result<bool> {
        Ok(self.asset_bytes(id)?.is_some_and(|(m, b)| snapshot::same_image((&m, &b), (mime, bytes))))
    }

    /// A digest of the image stored under `id`, which changes when another takes its place.
    pub fn asset_digest(&self, id: &str) -> Result<Option<String>> {
        let key: Option<String> = self
            .conn
            .query_row("SELECT storage_key FROM asset WHERE id = ?1 AND user_id = ?2", [id, LOCAL_USER], |r| r.get(0))
            .optional()
            .map_err(sql("read image key"))?
            .flatten();
        // Large images are already stored under their digest.
        if key.as_deref().is_some_and(crate::asset_files::is_key) {
            return Ok(key);
        }
        Ok(self.asset_bytes(id)?.map(|(_, bytes)| digest(&bytes)))
    }

    /// The ID and name of each design that uses image `id`, archived ones included.
    pub fn asset_users(&self, id: &str) -> Result<Vec<(String, String)>> {
        Ok(self.designs_using(id, "")?.into_iter().map(|(summary, _)| (summary.id, summary.name)).collect())
    }

    /// Every design but `except` that uses image `id`, oldest first.
    pub(crate) fn designs_using(&self, id: &str, except: &str) -> Result<Vec<(DesignSummary, Arc<Document>)>> {
        let designs: Vec<String> = self
            .conn
            // A shader's params are JSON inside JSON, and can spell the ID with escapes such as `\\u0041`.
            .prepare(r"SELECT id FROM design WHERE user_id = ?1 AND id <> ?2 AND (instr(canvas_document, ?3) > 0 OR instr(canvas_document, '\\u') > 0) ORDER BY created_at, id")
            .and_then(|mut stmt| stmt.query_map([LOCAL_USER, except, id], |r| r.get(0))?.collect())
            .map_err(sql("find designs sharing an image"))?;
        let mut sharing = Vec::new();
        for other in designs {
            let (summary, doc) = self.current_design(&other)?;
            if assets::draws(&doc, id) {
                sharing.push((summary, doc));
            }
        }
        Ok(sharing)
    }

    /// Moves the image under `id` to a new ID for every design but `design` that uses it.
    fn split_asset(&self, design: &str, id: &str) -> Result<()> {
        let fresh = sheet_model::new_id("asset");
        let mut sharing = Vec::new();
        for (summary, doc) in self.designs_using(id, design)? {
            // Sync counts fewer uses than a delete does. A design it can't point at the new ID is left alone.
            if !assets::references(&doc).contains(id) { continue; }
            let mut moved = (*doc).clone();
            assets::replace(&mut moved, id, &fresh);
            if moved != *doc { sharing.push((summary, moved)); }
        }
        let Some((first, _)) = sharing.first() else { return Ok(()) };
        // An image no single design owns shows in each of them.
        let owner = (sharing.len() == 1).then_some(&first.id);
        self.conn
            .execute("UPDATE asset SET id = ?1, design_id = ?2 WHERE id = ?3 AND user_id = ?4", params![fresh, owner, id, LOCAL_USER])
            .map_err(sql("keep the earlier image"))?;
        for (summary, doc) in sharing {
            self.save(&summary.id, &doc, summary.revision)?;
        }
        Ok(())
    }

    /// Saves an image under its own ID. Other designs using a different one keep theirs.
    pub(super) fn put_asset(&self, design: &str, id: &str, mime: &str, bytes: &[u8], staged: &mut Vec<String>) -> Result<()> {
        if self.has_asset(id, mime, bytes)? {
            return Ok(());
        }
        self.split_asset(design, id)?;
        self.conn.execute("DELETE FROM asset WHERE id = ?1 AND user_id = ?2", [id, LOCAL_USER]).map_err(sql("replace image"))?;
        self.save_asset(Some(design), id, id, mime, bytes, staged)
    }

    fn load_design(&self, mut link: Link, disk: Files) -> Result<bool> {
        let dir = link.root.join(FOLDER).join(link.folder.as_deref().unwrap_or_default());
        let (doc, entries, _) = read(&dir)?;
        if doc.id != link.id {
            return Err(error(format!("{} now holds a different design ID. Restore the ID in document.json.", dir.display())));
        }
        let mut images = Vec::new();
        let mut contents: BTreeMap<String, Arc<[u8]>> = BTreeMap::new();
        for id in assets::references(&doc) {
            let entry = entries.get(&*id).ok_or_else(|| snapshot::unlisted(&id))?;
            let path = asset_path(&id, entry)?;
            let (media, digest) = (media_type(entry), image_digest(entry));
            let hash = disk.get(&path);
            let held = || Ok::<_, crate::DbError>(digest.is_some() && self.asset_type(&id)?.as_deref() == Some(media) && self.file_digest(FORMAT, &id, media)?.as_deref() == digest);
            // Only a file with the right contents, or none, can be left unread.
            let known = match digest {
                Some(digest) => hash.is_none_or(|h| h == digest) && held()?,
                None => hash.is_some() && link.files.get(&path) == hash && self.asset_exists(&id)?,
            };
            if known {
                continue;
            }
            let bytes = match contents.get(&path) {
                Some(bytes) => bytes.clone(),
                None => {
                    let bytes = match (hash, digest) {
                        (Some(_), _) => Some(fs::read(dir.join(&path)).map_err(io(&dir))?),
                        // The next edit writes the file.
                        (None, Some(digest)) => super::revisions::lost_image(&link.root, "HEAD", digest)?,
                        (None, None) => None,
                    };
                    let bytes = bytes.ok_or_else(|| error(format!("{path} is missing. Add the image or remove the layer that uses it.")))?;
                    let bytes: Arc<[u8]> = image_bytes(&path, entry, bytes)?.into();
                    contents.insert(path, bytes.clone());
                    bytes
                }
            };
            if !held()? && !self.has_asset(&id, media, &bytes)? {
                images.push((id.to_string(), media.to_owned(), bytes));
            }
        }
        // Read again: a tool may still be writing.
        if scan(&dir)?.as_ref() != Some(&disk) {
            return Ok(true);
        }
        self.install(&mut link, doc, &images, disk, true)?;
        Ok(false)
    }

    /// Saves `doc` as the design, keeping edits its files never had. `disk` is what the
    /// folder holds; `written` says whether that is `doc`.
    fn install(&self, link: &mut Link, mut doc: Document, images: &[(String, String, Arc<[u8]>)], disk: Files, written: bool) -> Result<()> {
        let mut staged = Vec::new();
        let result = (|| {
            let writer = self.shared.writer();
            let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(sql("begin loading files"))?;
            let (summary, main) = self.current_design(&link.id)?;
            let revision = if same(&main, &doc) {
                summary.revision
            } else {
                self.keep_edits(link)?;
                doc.metadata.created_at = main.metadata.created_at;
                doc.metadata.updated_at = now_ms() as f64;
                doc.metadata.migrated_from = main.metadata.migrated_from;
                doc.metadata.migration_warnings.clone_from(&main.metadata.migration_warnings);
                if doc.name != summary.name {
                    self.rename(&link.id, &doc.name)?;
                }
                self.save(&link.id, &doc, summary.revision)?
            };
            for (id, mime, bytes) in images {
                self.put_asset(&link.id, id, mime, bytes, &mut staged)?;
            }
            link.files = disk;
            link.pending = None;
            link.name = doc.name.clone();
            link.revision = written.then_some(revision);
            self.save_link(link)?;
            tx.commit().map_err(sql("commit files"))?;
            drop(writer);
            self.shared.signal();
            Ok(())
        })();
        if result.is_err() {
            self.reclaim_asset_files(staged.iter().map(String::as_str))?;
        }
        result
    }

    /// Replaces a design's conflicted files with `outcome`. Of `folders`, only the linked one stays.
    pub(super) fn settle_files(&self, id: &str, outcome: &Snapshot, folders: &[(String, BTreeSet<String>)]) -> Result<()> {
        // Version 1 takes a pointer for the image, and version 2 would name the file after it.
        if outcome.format > 1 && outcome.assets.values().any(|(_, bytes)| snapshot::is_lfs_pointer(bytes)) {
            return Err(error("This design has images in Git LFS, which Sheet can't read from commits. Resolve its files in Git."));
        }
        let _lock = self.project_lock()?;
        let mut link = self.link(id, false)?.ok_or_else(|| error("This design is not in a project."))?;
        if git_busy(&link.root) {
            return Err(error("Another Git command is running. Try again when it finishes."));
        }
        let dir = link.root.join(FOLDER).join(link.folder.as_deref().unwrap_or_default());
        if read(&dir).is_ok() {
            return Err(error("These files have no conflicts any more. Sheet loads them in a moment."));
        }
        let mut disk = scan(&dir)?.unwrap_or_default();
        // A conflicted header lists no images, but both sides' are here.
        for (folder, images) in folders {
            for path in images.iter().filter(|path| has_file(&dir, path)) {
                let hash = hash_file(&dir.join(path))?;
                // Git moves the other side's images here when only one side renamed the folder.
                let moved = || path.strip_prefix("assets/sha256-").is_some_and(|name| fs::read(dir.join(path)).is_ok_and(|bytes| snapshot::is_named(&bytes, name)));
                if Some(folder) == link.folder.as_ref() || moved() {
                    disk.insert(path.clone(), hash);
                }
            }
        }
        let used = assets::references(&outcome.document);
        let kept: Vec<_> = outcome.assets.iter().filter(|(id, _)| used.contains(id.as_str())).map(|(id, (mime, bytes))| (id.clone(), mime.clone(), bytes.clone())).collect();
        self.install(&mut link, outcome.document.clone(), &kept, disk.clone(), false)?;
        let kept = link.folder.clone();
        let parent = link.root.join(FOLDER);
        self.write_design(link, disk, Some(outcome.format))?;
        for (dir, images) in folders.iter().filter(|(f, _)| Some(f) != kept.as_ref()).map(|(f, images)| (parent.join(f), images)) {
            if !is_dir(&dir) || header_id(&dir).as_deref() != Some(id) {
                continue;
            }
            let mut files: BTreeSet<_> = scan(&dir)?.unwrap_or_default().into_keys().collect();
            files.extend(images.iter().cloned());
            remove_files(&dir, files.iter().filter(|f| has_file(&dir, f)))?;
        }
        Ok(())
    }

    /// The digest of the file that a folder in version `format` has for image `id`.
    fn file_digest(&self, format: u32, id: &str, media: &str) -> Result<Option<String>> {
        if format == 1 || media != "image/svg+xml" {
            return self.asset_digest(id);
        }
        Ok(self.asset_bytes(id)?.map(|(_, bytes)| digest(&file_bytes(format, media, bytes))))
    }

    fn asset_type(&self, id: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT media_type FROM asset WHERE id = ?1 AND user_id = ?2", [id, LOCAL_USER], |r| r.get(0))
            .optional()
            .map_err(sql("read image type"))
    }

    /// Writes the designs in the project at `root` in the current version. Returns their folders.
    pub fn upgrade_project(&self, root: &Path) -> Result<Vec<String>> {
        self.sync_projects(Scope::Everything)?;
        let _lock = self.project_lock()?;
        let root = self.resolve_project_root(root)?;
        if !self.projects()?.iter().any(|p| p.root == root) {
            return Err(error(format!("Open {} as a project in Sheet first.", root.display())));
        }
        if git_busy(&root) {
            return Err(error("Another Git command is running. Try again when it finishes."));
        }
        for id in self.sync_ids(Scope::Everything)? {
            if let Some(DesignFiles { folder: Some(folder), error: Some(e), .. }) = self.design_files(&id)?.filter(|files| files.root == root) {
                return Err(error(format!("{FOLDER}/{folder} is not in sync, so nothing was upgraded. {e}")));
            }
        }
        let mut designs = Vec::new();
        for folder in folders(&root)? {
            let dir = root.join(FOLDER).join(&folder);
            if !is_file(&dir.join(JSON[0])) {
                continue;
            }
            // Nothing is written until every design can be.
            let unsynced = || error(format!("{FOLDER}/{folder} is not in sync, so nothing was upgraded. Open the design in Sheet to see why, then try again."));
            let id = header_id(&dir).ok_or_else(unsynced)?;
            let Some(link) = self.link(&id, true)? else {
                // Sheet leaves the files of an archived design alone.
                let archived = self.conn.query_row("SELECT archived_at IS NOT NULL FROM design WHERE id = ?1 AND user_id = ?2", [&id, LOCAL_USER], |r| r.get(0));
                if archived.optional().map_err(sql("look up project design"))? == Some(true) { continue } else { return Err(unsynced()) }
            };
            let disk = scan(&dir)?.unwrap_or_default();
            if link.root != root || link.folder.as_ref() != Some(&folder) || !link.wrote(&disk) {
                return Err(unsynced());
            }
            if written_format(&dir)? != FORMAT {
                for id in assets::references(&self.current_design(&link.id)?.1) {
                    let missing = || error(format!("Image {id} of {FOLDER}/{folder} is missing from the library, so nothing was upgraded. Replace it, then try again."));
                    let (media, bytes) = self.asset_bytes(&id)?.ok_or_else(missing)?;
                    if snapshot::is_lfs_pointer(&bytes) {
                        return Err(error(format!("{FOLDER}/{folder} has images that Git LFS has not fetched, so nothing was upgraded. Run git lfs pull, then try again.")));
                    }
                    let hash = digest(&file_bytes(FORMAT, &media, bytes));
                    let path = asset_path(&id, &image_entry(FORMAT, &media, &hash))?;
                    let file = dir.join(&path);
                    if file.symlink_metadata().is_ok() && !(is_file(&file) && hash_file(&file)? == hash) {
                        return Err(error(format!("Sheet did not write {FOLDER}/{folder}/{path} and needs that name, so nothing was upgraded. Move it out of the design's folder.")));
                    }
                }
                designs.push((link, disk, folder));
            }
        }
        let mut upgraded = Vec::new();
        for (link, disk, folder) in designs {
            if self.write_design(link, disk, Some(FORMAT))? {
                return Err(error(format!("{FOLDER}/{folder} changed meanwhile. Run the upgrade again.")));
            }
            upgraded.push(folder);
        }
        Ok(upgraded)
    }

    fn asset_exists(&self, id: &str) -> Result<bool> {
        self.conn
            .query_row("SELECT EXISTS (SELECT 1 FROM asset WHERE id = ?1 AND user_id = ?2)", [id, LOCAL_USER], |r| r.get(0))
            .map_err(sql("look up image"))
    }
}

fn read(dir: &Path) -> Result<(Document, BTreeMap<String, String>, u32)> {
    let mut left = MAX_BYTES;
    let mut files = BTreeMap::new();
    for path in scan(dir)?.unwrap_or_default().into_keys().filter(|p| !p.starts_with("assets/")) {
        let bytes = fs::read(dir.join(&path)).map_err(io(dir))?;
        left = left.checked_sub(bytes.len() as u64).ok_or_else(|| error("The design's files exceed 512 MiB."))?;
        files.insert(path, bytes);
    }
    snapshot::read_document(dir, &mut files)
}

#[cfg(test)]
mod tests;
