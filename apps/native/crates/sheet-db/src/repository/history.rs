//! A design's history is the Git log of its folder. Sheet reads it and never
//! writes to Git: putting a commit back only edits the design.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rusqlite::TransactionBehavior;
use sheet_model::Document;

use super::projects::{FOLDER, written_format};
use super::snapshot::is_lfs_pointer;
use super::{Result, Snapshot, command, error, process, revisions, same};
use crate::{Db, sql};

const LIMIT: &str = "200";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub subject: String,
    pub author: String,
    pub at_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changes {
    None,
    Uncommitted,
    /// An ignore rule keeps the files out of Git.
    Ignored,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct History {
    /// `None` when Git has no branch checked out.
    pub branch: Option<String>,
    pub changes: Changes,
    /// Commits that touched this design, newest first.
    pub commits: Vec<Commit>,
    /// Changes here mean the history may have, too.
    pub git_dir: PathBuf,
}

/// What putting a commit back did.
#[derive(Debug)]
pub struct Restored {
    pub revision: i64,
    pub document: Document,
    /// The library copy holding edits Git did not have.
    pub kept: Option<String>,
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let output = command(root).arg("--literal-pathspecs").args(args).output().map_err(|e| error(format!("Could not start Git ({e}). Install Git to see this design's history.")))?;
    if !output.status.success() {
        return Err(process::failure(&output, "Git could not read this design's history. Check the repository and try again."));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end_matches(['\r', '\n']).to_owned())
}

fn is_repository(root: &Path) -> Result<bool> {
    let output = command(root).args(["rev-parse", "--is-inside-work-tree"]).output().map_err(|e| error(format!("Could not start Git ({e}). Install Git to see this design's history.")))?;
    if output.status.success() {
        return Ok(true);
    }
    if String::from_utf8_lossy(&output.stderr).contains("not a git repository") {
        return Ok(false);
    }
    Err(process::failure(&output, "Git could not read this folder. Check the repository and try again."))
}

pub fn resolved_head(root: &Path) -> Result<Option<String>> {
    let output = command(root).args(["rev-parse", "--verify", "--quiet", "HEAD"]).output().map_err(error)?;
    Ok(output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()))
}

/// The folder under every name it had, so a renamed design keeps its history.
/// Git also follows a new design to one it resembles; the ID tells them apart.
fn paths(root: &Path, folder: &str, id: &str) -> Result<Vec<String>> {
    let mut paths = vec![format!("{FOLDER}/{folder}")];
    let prefix = git(root, &["rev-parse", "--show-prefix"])?;
    let header = format!("{FOLDER}/{folder}/document.json");
    let log = git(root, &["log", "--follow", "-z", "--format=%x1e%H", "--name-only", "-n", LIMIT, "--", &header])?;
    for entry in log.split('\u{1e}') {
        let mut parts = entry.split(['\0', '\n']).filter(|p| !p.is_empty());
        let Some(hash) = parts.next() else { continue };
        for line in parts {
            let Some(dir) = line.strip_prefix(&prefix).and_then(|p| p.strip_suffix("/document.json")) else { continue };
            if !dir.strip_prefix(FOLDER).is_some_and(|d| d.starts_with('/')) || paths.iter().any(|p| p == dir) {
                continue;
            }
            if revisions::header_id(root, hash, dir)?.as_deref() != Some(id) {
                return Ok(paths);
            }
            paths.push(dir.to_owned());
        }
    }
    Ok(paths)
}

fn commits(root: &Path, folder: &str, id: &str) -> Result<Vec<Commit>> {
    let paths = paths(root, folder, id)?;
    let mut args = vec!["-c", "log.showSignature=false", "log", "-z", "--format=%x00%H%x00%an%x00%ct%x00%s",
        "--relative", "--name-only", "--no-renames", "--diff-merges=first-parent", "-n", LIMIT, "--"];
    args.extend(paths.iter().map(String::as_str));
    let log = git(root, &args)?;
    if log.is_empty() { return Ok(Vec::new()); }
    revisions::batch(root, |blobs| {
        let mut fields = log.split_terminator('\0').peekable();
        let mut commits = Vec::new();
        while let Some("") = fields.next() {
            let (Some(hash), Some(author), Some(seconds), Some(subject)) = (fields.next(), fields.next(), fields.next(), fields.next()) else { break };
            let mut changed = BTreeSet::new();
            while let Some(file) = fields.next_if(|f| !f.is_empty()) {
                let file = file.strip_prefix('\n').unwrap_or(file);
                if let Some(path) = paths.iter().find(|p| file.strip_prefix(p.as_str()).is_some_and(|s| s.starts_with('/'))) {
                    changed.insert(path);
                }
            }
            for path in changed {
                if blobs.header_id(hash, path)?.as_deref() == Some(id) {
                    let at_ms = seconds.parse::<i64>().map_err(error)?.saturating_mul(1000);
                    commits.push(Commit { hash: hash.into(), author: author.into(), at_ms, subject: subject.into() });
                    break;
                }
            }
        }
        Ok(commits)
    })
}

pub type Stamps = [Option<SystemTime>; 3];

/// Commits, staging and switching branches each touch one of these.
pub fn stamps(git_dir: &Path) -> Stamps {
    ["HEAD", "index", "logs/HEAD"].map(|f| std::fs::metadata(git_dir.join(f)).and_then(|m| m.modified()).ok())
}

/// Reads the log of design `id`, kept in `designs/<folder>` of `root`. `None` outside a repository.
pub fn read(root: &Path, folder: &str, id: &str) -> Result<Option<History>> {
    if !is_repository(root)? {
        return Ok(None);
    }
    let status = git(root, &["status", "--porcelain", "--ignored", "--untracked-files=all", "--", &format!("{FOLDER}/{folder}")])?;
    let changes = if status.is_empty() {
        Changes::None
    } else if status.lines().all(|l| l.starts_with("!!")) {
        Changes::Ignored
    } else {
        Changes::Uncommitted
    };
    let branch = command(root).args(["symbolic-ref", "--quiet", "--short", "HEAD"]).output().map_err(error)?;
    let branch = branch.status.success().then(|| String::from_utf8_lossy(&branch.stdout).trim().to_owned());
    let commits = if resolved_head(root)?.is_some() { commits(root, folder, id)? } else { Vec::new() };
    let git_dir = PathBuf::from(git(root, &["rev-parse", "--absolute-git-dir"])?);
    Ok(Some(History { branch, changes, commits, git_dir }))
}

/// The design `id` as commit `hash` has it. `None` when it is not there.
pub fn at(root: &Path, folder: &str, id: &str, hash: &str) -> Result<Option<Snapshot>> {
    if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(error("Choose a commit from History."));
    }
    for path in paths(root, folder, id)? {
        if revisions::header_id(root, hash, &path)?.as_deref() == Some(id) {
            return revisions::read(root, hash, &path);
        }
    }
    Ok(None)
}

impl Db {
    /// The designs in the project at `root` with changes Git has not committed.
    pub fn uncommitted(&self, root: &Path) -> Result<BTreeSet<String>> {
        if !is_repository(root)? {
            return Ok(BTreeSet::new());
        }
        // Status paths start at the top of the repository, not at `root`.
        let prefix = format!("{}{FOLDER}/", git(root, &["rev-parse", "--show-prefix"])?);
        let status = git(root, &["status", "--porcelain", "-z", "--no-renames", "--untracked-files=all", "--", FOLDER])?;
        let folders: BTreeSet<_> = status.split('\0').filter_map(|entry| entry.get(3..)?.strip_prefix(&prefix)?.split_once('/')).map(|(folder, _)| folder).collect();
        let root = root.to_str().ok_or_else(|| error("Choose a project folder with a UTF-8 path."))?;
        let mut stmt = self
            .conn
            .prepare_cached("SELECT design_id, folder FROM project_design WHERE user_id = ?1 AND root = ?2 AND folder IS NOT NULL")
            .map_err(sql("list design folders"))?;
        let designs = stmt
            .query_map([crate::LOCAL_USER, root], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .and_then(Iterator::collect::<std::result::Result<Vec<_>, _>>)
            .map_err(sql("read design folders"))?;
        Ok(designs.into_iter().filter(|(_, folder)| folders.contains(folder.as_str())).map(|(id, _)| id).collect())
    }

    /// Makes the design look like commit `hash`. The next sync writes its files,
    /// so it shows up in Git as an uncommitted change.
    pub fn restore_commit(&self, id: &str, hash: &str, expected: i64, expected_branch: Option<&str>) -> Result<Restored> {
        let files = self.design_files(id)?.ok_or_else(|| error("Add this design to a project to use its Git history."))?;
        let folder = files.folder.ok_or_else(|| error("This design has no files yet. Save it first."))?;
        let Some(Snapshot { mut document, assets, .. }) = at(&files.root, &folder, id, hash)? else {
            return Err(error("This design is not in that commit, so there is nothing to restore."));
        };
        let _lock = self.project_lock()?;
        // Version 1 takes a pointer for the image, and version 2 would name the file after it.
        if assets.values().any(|(_, bytes)| is_lfs_pointer(bytes)) && written_format(&files.root.join(FOLDER).join(&folder))? > 1 {
            return Err(error("That commit has images in Git LFS, which Sheet can't read from commits. Check it out in Git instead."));
        }
        let uncommitted = read(&files.root, &folder, id)?.is_none_or(|h| h.changes != Changes::None);
        let mut staged = Vec::new();
        let writer = self.shared.writer();
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(sql("begin restoring commit"))?;
        let result = (|| {
            let (summary, now) = self.current_design(id)?;
            if summary.revision != expected || super::branch::current(&files.root).as_deref() != expected_branch {
                return Err(crate::DbError::Conflict { design: id.into(), expected, actual: summary.revision });
            }
            // Renaming would also move the folder in Git.
            document.name.clone_from(&summary.name);
            let mut images = false;
            for (key, (mime, bytes)) in &assets {
                images |= !self.has_asset(key, mime, bytes)?;
            }
            if same(&now, &document) && !images {
                return Ok(Restored { revision: summary.revision, document: (*now).clone(), kept: None });
            }
            let kept = if uncommitted || self.unwritten(id)? { self.keep_copy(id)? } else { None };
            document.metadata.created_at = now.metadata.created_at;
            document.metadata.updated_at = crate::now_ms() as f64;
            document.metadata.migrated_from = now.metadata.migrated_from;
            document.metadata.migration_warnings.clone_from(&now.metadata.migration_warnings);
            for (key, (mime, bytes)) in &assets {
                self.put_asset(id, key, mime, bytes, &mut staged)?;
            }
            let revision = self.save(id, &document, expected)?;
            tx.commit().map_err(sql("commit restoring commit"))?;
            Ok(Restored { revision, document, kept })
        })();
        drop(writer);
        drop(_lock);
        match &result {
            Ok(_) => self.shared.signal(),
            Err(_) => self.reclaim_asset_files(staged.iter().map(String::as_str))?,
        }
        result
    }
}

#[cfg(test)]
mod tests;
