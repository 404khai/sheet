//! Git transports selected versions. Autosave never touches a checkout.
//! Only an explicit design-only commit stages files.
mod checkpoint;
pub mod connect;
mod process;
mod publication;
mod remote;
pub use publication::{Publication, PublicationReview, PullRequest};
pub mod revisions;
mod snapshot;
pub(super) use checkpoint::recover_writes;
pub use snapshot::Snapshot;

use rusqlite::{OptionalExtension, params};
use sheet_model::Document;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{Db, DbError, LOCAL_USER, now_ms, sql};

type Result<T> = std::result::Result<T, DbError>;
fn error(e: impl std::fmt::Display) -> DbError {
    DbError::Invalid(e.to_string())
}
fn io(e: std::io::Error) -> DbError {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => {
            return error("Access denied. Check the repository’s file permissions or choose a writable checkout. Your local version is safe.");
        }
        std::io::ErrorKind::StorageFull => return error("The disk is full. Free some space and retry. Your local version is safe."),
        _ => {}
    }
    error(format!("Could not access the design in Git ({e}). Check permissions and available space. Your local version is safe."))
}

fn safe_key(id: &str) -> bool {
    !id.is_empty() && id.len() <= 150 && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub root: PathBuf,
    pub branch: String,
}

fn command(root: &Path) -> Command {
    let mut git = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        git.creation_flags(0x08000000);
    }
    git.current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("LC_ALL", "C")
        .env("GCM_INTERACTIVE", "never")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GIT_ASKPASS", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0");
    git
}

fn text(folder: &Path, args: &[&str]) -> Result<String> {
    let output = command(folder).args(args).output().map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => error("Git cannot access this folder. Check your permissions or connect another checkout."),
        std::io::ErrorKind::NotFound if !folder.is_dir() => error("The Git folder is missing. Restore it or reconnect to its new location."),
        _ => error(format!("Could not start Git ({e}). Check the folder and Git installation.")),
    })?;
    if !output.status.success() {
        return Err(process::failure(&output, "Git could not read this checkout. Check the repository and switch to a local branch."));
    }
    Ok(String::from_utf8(output.stdout).map_err(error)?.trim_end_matches(['\r', '\n']).to_owned())
}

/// Use Git's worktree-specific lock names. A switch takes the index lock
/// before updating checkout files. Never remove a lock owned by another client.
fn lock(dir: &Path, name: &str) -> Result<tempfile::TempPath> {
    tempfile::Builder::new().prefix(name).rand_bytes(0).tempfile_in(dir).map(|file| file.into_temp_path()).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => error("Git is busy. Wait for the other Git operation to finish and retry."),
        _ => io(e),
    })
}

struct CheckoutLock {
    dir: PathBuf,
    index: tempfile::TempPath,
}

impl CheckoutLock {
    fn acquire(tree: &Worktree) -> Result<Self> {
        let dir = PathBuf::from(text(&tree.root, &["rev-parse", "--absolute-git-dir"])?);
        let index = lock(&dir, "index.lock")?;
        tree.verify()?;
        Worktree::ready(&dir)?;
        Ok(Self { dir, index })
    }

    fn commit(self, tree: &Worktree, id: &str, message: &str, expected: &str) -> Result<String> {
        let path = format!("design/{id}");
        let stage = tempfile::tempdir_in(&self.dir).map_err(io)?;
        let isolated = stage.path().join("index");
        let index = self.dir.join("index");
        let run = |target: &Path, args: &[&str], fallback: &str| {
            let output = command(&tree.root)
                .env("GIT_INDEX_FILE", target)
                .env("SHEET_EXPECTED_HEAD", format!("refs/heads/{}", tree.branch))
                .args(args)
                .output()
                .map_err(io)?;
            if !output.status.success() {
                return Err(process::failure(&output, fallback));
            }
            Ok(output.stdout)
        };
        let head = tree.head()?;
        run(&isolated, &["read-tree", head.as_deref().unwrap_or("--empty")], "Git could not read the starting commit.")?;
        run(&isolated, &["add", "-A", "--", &path], "Git could not stage the design. Check ignore rules and permissions.")?;
        let staged = run(&isolated, &["write-tree"], "Git could not prepare the design commit.")?;
        let staged = std::str::from_utf8(&staged).map_err(error)?.trim();
        if revisions::fingerprint(&tree.root, staged, id)? != expected {
            return Err(error("The staged design differs from the saved version. Check for edits or Git filters before committing."));
        }
        // Prepare the user's index separately so hooks and commits only see the verified design.
        if index.try_exists().map_err(io)? {
            fs::copy(&index, &self.index).map_err(io)?;
        } else {
            run(&self.index, &["read-tree", "--empty"], "Git could not initialize the index. Check the repository and try again.")?;
        }
        run(&self.index, &["reset", "-q", staged, "--", &path], "Git could not prepare the index. Check the repository and try again.")?;
        tree.verify()?;
        if tree.head()? != head {
            return Err(error("The branch moved while staging. Refresh History and review the new commit."));
        }
        // Also reject a direct ref change at Git's prepared transaction on
        // versions with configurable hooks. Do not replace user hooks.
        const GUARD: &str =
            r#"hook.sheet-checkout.command=if test "$1" = prepared; then test "$(git symbolic-ref -q HEAD)" = "$SHEET_EXPECTED_HEAD" || exit 1; fi; :"#;
        run(
            &isolated,
            &["-c", "hook.sheet-checkout.event=reference-transaction", "-c", GUARD, "commit", "-m", message],
            "Git could not commit. The original index is unchanged. Check the branch, author, signing and hooks.",
        )?;
        let commit = text(&tree.root, &["rev-parse", "--verify", &format!("refs/heads/{}", tree.branch)])?;
        if text(&tree.root, &["rev-parse", &format!("{commit}^{{tree}}")])? != staged {
            return Err(error("The commit differs from the reviewed files. Check Git hooks, the new commit and the original index before pushing."));
        }
        self.index.persist(&index).map_err(|e| error(format!("Git committed but could not update the index ({e}). Review staged files in Git.")))?;
        Ok(commit)
    }
}

impl Worktree {
    pub fn discover(folder: &Path) -> Result<Self> {
        let git = |args: &[&str]| text(folder, args);
        let root = PathBuf::from(git(&["rev-parse", "--show-toplevel"])?);
        let reference = git(&["symbolic-ref", "HEAD"])?;
        let branch = reference.strip_prefix("refs/heads/").ok_or_else(|| error("Switch to a local Git branch first."))?.to_owned();
        Ok(Self { root, branch })
    }

    fn directory(&self, id: &str) -> Result<PathBuf> {
        if !safe_key(id) {
            return Err(error("Invalid design identifier."));
        }
        let parent = self.root.join("design");
        match parent.symlink_metadata() {
            Ok(meta) if !meta.is_dir() => return Err(error("The repository’s design path must be a directory without symlinks.")),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
            _ => {}
        }
        Ok(parent.join(id))
    }

    fn verify(&self) -> Result<()> {
        if Self::discover(&self.root)? != *self {
            return Err(error(format!("The Git branch changed. Switch back to {} or connect the new branch to a draft.", self.branch)));
        }
        Ok(())
    }

    fn ready(git: &Path) -> Result<()> {
        for marker in ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply", "sequencer", "BISECT_START"] {
            if git.join(marker).try_exists().map_err(io)? {
                return Err(error("Finish the merge, rebase or other operation in Git before continuing."));
            }
        }
        Ok(())
    }

    fn index_status(&self, id: &str) -> Result<Status> {
        let status = text(&self.root, &["status", "--porcelain", "--ignored", "--untracked-files=all", "--", &format!("design/{id}")])?;
        Ok(if status.is_empty() {
            Status::Committed
        } else if status.lines().all(|s| s.starts_with(' ') || s.starts_with("??")) {
            Status::Written
        } else {
            Status::ReviewIndex
        })
    }

    fn select(&self, folder: &Path) -> Result<PathBuf> {
        let chosen = folder.canonicalize().map_err(io)?;
        let root = self.root.canonicalize().map_err(io)?;
        if chosen != root && chosen != root.join("design") {
            return Ok(chosen);
        }
        let parent = self.root.join("design");
        if !parent.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(error("No Sheet designs here. Choose a checkout with a design folder."));
        }
        let mut found = None;
        for entry in fs::read_dir(&parent).map_err(io)? {
            let entry = entry.map_err(io)?;
            if entry.file_name().to_string_lossy().starts_with("design_") && entry.file_type().map_err(io)?.is_dir() {
                if found.is_some() {
                    return Err(error("This repository has several designs. Choose a specific folder inside design/."));
                }
                found = Some(entry.path());
            }
        }
        found.ok_or_else(|| error("No Sheet checkpoints found. Choose a folder inside design/."))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub tree: Worktree,
    pub version: Option<String>,
    fingerprint: Option<String>,
}

#[derive(Debug)]
pub enum Status {
    Switched(String),
    Incoming,
    Missing,
    Local,
    Written,
    ReviewIndex,
    Committed,
}

impl Link {
    pub fn inspect(&self, id: &str) -> Result<(Status, Vec<String>)> {
        let tree = Worktree::discover(&self.tree.root)?;
        if tree.root != self.tree.root {
            return Err(error("This folder is no longer the connected Git checkout. Reconnect the repository in History."));
        }
        let remotes = text(&tree.root, &["remote"])?.lines().map(str::to_owned).collect();
        if tree.branch != self.tree.branch {
            return Ok((Status::Switched(tree.branch), remotes));
        }
        let files = current(&tree.directory(id)?)?;
        let state = if files.is_none() && self.fingerprint.is_some() {
            Status::Missing
        } else if files != self.fingerprint {
            Status::Incoming
        } else if self.version.is_none() {
            Status::Local
        } else {
            tree.index_status(id)?
        };
        Ok((state, remotes))
    }
}

pub struct Opened {
    pub design: String,
    pub draft: Option<String>,
}

fn current(dir: &Path) -> Result<Option<String>> {
    match dir.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
        Ok(_) => snapshot::fingerprint(dir).map(Some),
    }
}

pub(super) fn migrate(conn: &rusqlite::Connection) -> Result<()> {
    let missing = || {
        conn.query_row("SELECT NOT EXISTS (SELECT 1 FROM pragma_table_info('design_repository') WHERE name='main_version')", [], |r| r.get::<_, bool>(0))
            .map_err(sql("check Git checkpoint schema"))
    };
    if missing()? {
        let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate).map_err(sql("begin Git checkpoint migration"))?;
        if missing()? {
            tx.execute_batch(
                "ALTER TABLE design_repository ADD COLUMN main_version TEXT;
                 ALTER TABLE design_repository ADD COLUMN main_fingerprint TEXT;",
            )
            .map_err(sql("track the Main checkpoint reviewed by a draft"))?;
        }
        tx.commit().map_err(sql("commit Git checkpoint migration"))?;
    }
    Ok(())
}

impl Db {
    // The standalone stdio server and the desktop can be separate processes.
    // Keep only the latest result for the focused canvas, cleared with focus.
    pub fn notify_git(&self, id: &str, draft: Option<&str>, message: Option<&str>) -> Result<()> {
        let affected = self
            .conn
            .execute(
                "INSERT INTO editor_git_notice(user_id, design_id, draft_id, stamp, message)
             SELECT user_id, design_id, draft_id, ?4, ?5 FROM editor_focus
             WHERE user_id=?1 AND design_id=?2 AND draft_id IS ?3
             ON CONFLICT(user_id) DO UPDATE SET design_id=excluded.design_id, draft_id=excluded.draft_id,
               stamp=max(excluded.stamp,editor_git_notice.stamp+1), message=excluded.message",
                params![LOCAL_USER, id, draft, now_ms(), message],
            )
            .map_err(sql("notify editor of Git action"))?;
        if affected != 0 {
            self.signal_if_committed();
        }
        Ok(())
    }

    pub fn git_notice(&self, id: &str, draft: Option<&str>, since: i64) -> Result<Option<(i64, Option<String>)>> {
        self.conn
            .query_row(
                "SELECT stamp, message FROM editor_git_notice WHERE user_id=?1 AND design_id=?2 AND draft_id IS ?3 AND stamp>?4",
                params![LOCAL_USER, id, draft, since],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(sql("read Git notice"))
    }

    fn checkpoint_message(&self, id: &str, draft: Option<&str>, version: &str) -> Result<String> {
        self.conn
            .query_row(
                "SELECT message FROM design_version WHERE id=?1 AND user_id=?2 AND design_id=?3 AND draft_id IS ?4",
                params![version, LOCAL_USER, id, draft],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql("read Git checkpoint"))?
            .ok_or_else(|| error("Select a saved version of this design and draft."))
    }

    /// Never stage the application, replace a partial stage, bypass hooks, or
    /// let an ignore rule silently drop one of a checkpoint's dependencies.
    pub fn commit_repository(&self, id: &str, draft: Option<&str>, expected: &Link) -> Result<String> {
        let version = expected.version.as_deref().ok_or_else(|| error("Write a saved version first."))?;
        let message = self.checkpoint_message(id, draft, version)?;
        let checkout = CheckoutLock::acquire(&expected.tree)?;
        if self.repository(id, draft)?.as_ref() != Some(expected)
            || self.live_design_revision(id, draft)?.is_none()
            || !matches!(expected.inspect(id)?.0, Status::Written)
        {
            return Err(error("The branch or design changed. Refresh History before committing."));
        }
        let digest = expected.fingerprint.as_deref().ok_or_else(|| error("Write a saved version before committing."))?;
        checkout.commit(&expected.tree, id, &message, digest)
    }

    pub fn repository(&self, id: &str, draft: Option<&str>) -> Result<Option<Link>> {
        self.conn
            .query_row(
                "SELECT worktree, branch, base_version, fingerprint FROM design_repository WHERE design_id=?1 AND user_id=?2 AND target=?3",
                params![id, LOCAL_USER, draft.unwrap_or("")],
                |r| Ok(Link { tree: Worktree { root: PathBuf::from(r.get::<_, String>(0)?), branch: r.get(1)? }, version: r.get(2)?, fingerprint: r.get(3)? }),
            )
            .optional()
            .map_err(sql("read Git connection"))
    }

    pub fn disconnect_repository(&self, id: &str, draft: Option<&str>) -> Result<()> {
        self.conn
            .execute("DELETE FROM design_repository WHERE design_id=?1 AND user_id=?2 AND target=?3", params![id, LOCAL_USER, draft.unwrap_or("")])
            .map_err(sql("disconnect repository"))?;
        Ok(())
    }

    /// An incoming draft can include local edits made after the Git import.
    /// Mark the resulting Main version as written only on an exact match.
    pub(crate) fn accept_checkpoint(&self, id: &str, draft: &str, version: &str, merged: &Document) -> Result<()> {
        let Some(incoming) = self.repository(id, Some(draft))? else { return Ok(()) };
        let Some(main) = self.repository(id, None)? else { return Ok(()) };
        let Some(base) = incoming.version else { return Ok(()) };
        if main.tree != incoming.tree {
            return Ok(());
        }
        // Applying a draft never writes files. Only hand off its checkpoint if
        // Main still tracks the exact version it tracked when the draft was linked.
        let version = if same(&self.version_document(&base)?, merged) { version } else { &base };
        self.conn
            .execute(
                "UPDATE design_repository AS main SET base_version=?4, fingerprint=?5
                 WHERE design_id=?1 AND user_id=?2 AND target='' AND EXISTS (
                    SELECT 1 FROM design_repository AS draft WHERE draft.design_id=?1 AND draft.user_id=?2 AND draft.target=?3
                    AND draft.main_version IS main.base_version AND draft.main_fingerprint IS main.fingerprint)",
                params![id, LOCAL_USER, draft, version, incoming.fingerprint],
            )
            .map_err(sql("accept Git checkpoint"))?;
        Ok(())
    }

    fn link(&self, id: &str, draft: Option<&str>, link: &Link) -> Result<()> {
        let root = link.tree.root.to_str().ok_or_else(|| error("Choose a repository with a UTF-8 path."))?;
        self.conn
            .execute(
                "INSERT OR REPLACE INTO design_repository (design_id,user_id,target,worktree,branch,base_version,fingerprint,main_version,main_fingerprint)
                 SELECT ?1,?2,?3,?4,?5,?6,?7,main.base_version,main.fingerprint FROM (SELECT 1)
                 LEFT JOIN design_repository AS main ON ?3<>'' AND main.target='' AND main.design_id=?1 AND main.user_id=?2
                   AND main.worktree=?4 AND main.branch=?5",
                params![id, LOCAL_USER, draft.unwrap_or(""), root, link.tree.branch, link.version, link.fingerprint],
            )
            .map_err(sql("connect Git repository"))?;
        Ok(())
    }

    pub fn connect_repository(&self, id: &str, draft: Option<&str>, folder: &Path) -> Result<Link> {
        self.connect_checkout(id, draft, folder, self.repository(id, draft)?)
    }

    fn connect_checkout(&self, id: &str, draft: Option<&str>, folder: &Path, previous: Option<Link>) -> Result<Link> {
        let tree = Worktree::discover(folder)?;
        let dir = tree.directory(id)?;
        let (revision, doc) = self.live_document(id, draft)?;
        let mut fingerprint = None;
        let mut checkpoint = None;
        if dir.try_exists().map_err(io)? {
            let (existing, digest) = Snapshot::read(&dir)?;
            fingerprint = Some(digest);
            let mut candidates = vec![(*doc).clone()];
            candidates.push(self.head(id, draft, &doc)?);
            let Some(base) = candidates.into_iter().find(|d| same(d, &existing.document)) else {
                return Err(error("This checkout contains different changes. Use Open from Git to review them first."));
            };
            for (asset, bytes) in existing.assets {
                if self.asset_bytes(&asset)?.as_ref() != Some(&bytes) {
                    return Err(error("Images differ. Use Open from Git to review this design."));
                }
            }
            checkpoint = Some(base);
        }
        tree.verify()?;
        // Keep the write lock off the network and filesystem scans. A second
        // window can change the connection or close a draft while those run.
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate).map_err(sql("begin Git connection"))?;
        if self.repository(id, draft)? != previous || self.live_design_revision(id, draft)? != Some(revision) {
            return Err(error("The design or Git connection changed. Refresh History and try again."));
        }
        let version = checkpoint.map(|base| self.repository_version(id, draft, &base)).transpose()?;
        let link = Link { tree, version, fingerprint };
        self.link(id, draft, &link)?;
        tx.commit().map_err(sql("save Git connection"))?;
        Ok(link)
    }

    fn repository_version(&self, id: &str, draft: Option<&str>, doc: &Document) -> Result<String> {
        let head: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM design_version WHERE design_id=?1 AND user_id=?2 AND draft_id IS ?3
             ORDER BY created_at DESC, rowid DESC LIMIT 1",
                params![id, LOCAL_USER, draft],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql("read latest Git version"))?;
        if let Some(head) = head
            && same(&self.version_document(&head)?, doc)
        {
            return Ok(head);
        }
        self.commit(id, draft, "Git checkpoint", doc, false)?.map(|v| v.id).ok_or_else(|| error("Could not record the Git checkpoint."))
    }

    /// Select an existing association on this checkout or fork the local target.
    /// A branch with its own checkpoint takes the normal incoming review path.
    pub fn repository_draft(&self, id: &str, from: Option<&str>, root: &Path) -> Result<Opened> {
        let tree = Worktree::discover(root)?;
        for draft in self.drafts(id)? {
            if draft.status == crate::branches::Status::Active && self.repository(id, Some(&draft.id))?.is_some_and(|l| l.tree == tree) {
                return Ok(Opened { design: id.into(), draft: Some(draft.id) });
            }
        }
        let dir = tree.directory(id)?;
        if dir.try_exists().map_err(io)? {
            return self.open_repository(&dir);
        }
        if self.repository(id, None)?.is_some_and(|l| l.tree == tree) {
            return Ok(Opened { design: id.into(), draft: None });
        }
        let tx = self.conn.unchecked_transaction().map_err(sql("begin Git draft"))?;
        let draft = self.create_draft_from(id, &tree.branch, from)?;
        self.link(id, Some(&draft.id), &Link { tree, version: None, fingerprint: None })?;
        tx.commit().map_err(sql("create Git draft"))?;
        Ok(Opened { design: id.into(), draft: Some(draft.id) })
    }

    /// Write exactly the version selected in History, even if an agent edits
    /// the live canvas during serialization. Only this design directory moves.
    pub fn publish_version(&self, id: &str, draft: Option<&str>, version: &str, expected: &Link) -> Result<Link> {
        self.checkpoint_message(id, draft, version)?;
        let tree = &expected.tree;
        tree.verify()?;
        tree.directory(id)?;
        let parent = tree.root.join("design");
        fs::create_dir_all(&parent).map_err(io)?;
        checkpoint::recover_checkout(&self.conn, tree)?;
        let stage = tempfile::Builder::new().prefix(".sheet-write-").rand_bytes(20).tempdir_in(&parent).map_err(io)?;
        let next = stage.path().join(id);
        let snapshot = Snapshot::collect(self, self.version_document(version)?)?;
        if snapshot.document.id != id || !id.starts_with("design_") {
            return Err(error("This version has a different design ID. Save a fresh version and retry."));
        }
        snapshot.write(&next)?;
        let fingerprint = snapshot::fingerprint(&next)?;
        let write = checkpoint::Write::begin(&self.conn, &stage, id, expected, &fingerprint)?;
        let link = Link { tree: tree.clone(), version: Some(version.into()), fingerprint: Some(fingerprint) };
        let result = self.install_checkpoint(id, draft, expected, &link, stage, &write);
        if let Err(e) = write.finish(&self.conn) {
            return Err(match result {
                Ok(()) => error(format!("The checkpoint was written, but recovery cleanup failed ({e}). Reopen the library before retrying.")),
                Err(reason) => error(format!("{reason} Recovery cleanup also failed ({e}). Reopen the library.")),
            });
        }
        result.map(|()| link)
    }

    fn install_checkpoint(
        &self,
        id: &str,
        draft: Option<&str>,
        expected: &Link,
        link: &Link,
        stage: tempfile::TempDir,
        write: &checkpoint::Write,
    ) -> Result<()> {
        let tree = &link.tree;
        let next = stage.path().join(id);
        let old = stage.path().join("previous");
        let _locks = write.lock(tree)?;
        tree.verify()?;
        let dir = tree.directory(id)?;
        if matches!(tree.index_status(id)?, Status::ReviewIndex) {
            return Err(error("Resolve staged, ignored or conflicted design files in Git before writing."));
        }
        if current(&dir)? != expected.fingerprint {
            return Err(error("This design changed in Git. Open it from Git and review the changes before writing again."));
        }
        let tx = self.conn.unchecked_transaction().map_err(sql("begin checkpoint"))?;
        if self.repository(id, draft)?.as_ref() != Some(expected) || self.live_design_revision(id, draft)?.is_none() {
            return Err(error("The Git connection or draft changed. Reopen History and retry."));
        }
        self.link(id, draft, link)?;
        write.mark_committed(&tx)?;
        if link.fingerprint != expected.fingerprint {
            if expected.fingerprint.is_some() {
                fs::rename(&dir, &old).map_err(io)?;
            }
            let install = (|| {
                // Check the actual directory we moved. Another process can write
                // between the preflight scan and the rename.
                if current(&old)? != expected.fingerprint {
                    return Err(error("The design changed during the write. Review the changes in Git first."));
                }
                fs::rename(&next, &dir).map_err(io)
            })();
            if let Err(e) = install {
                if expected.fingerprint.is_some() && fs::rename(&old, &dir).is_err() {
                    let backup = stage.keep();
                    return Err(error(format!("Could not install the checkpoint ({e}). Recover the previous design from {}/previous.", backup.display())));
                }
                return Err(e);
            }
        }
        if let Err(e) = tx.commit() {
            if link.fingerprint != expected.fingerprint {
                let restore = (|| {
                    fs::rename(&dir, &next).map_err(io)?;
                    if expected.fingerprint.is_some() {
                        fs::rename(&old, &dir).map_err(io)?;
                    }
                    if current(&next)? != link.fingerprint {
                        return Err(error("The installed files changed during the write."));
                    }
                    Ok(())
                })();
                if let Err(reason) = restore {
                    let saved = stage.keep();
                    return Err(error(format!("Could not track the checkpoint ({e}). {reason} Check the checkout and recovery files in {}.", saved.display())));
                }
            }
            return Err(error(format!("Could not track the checkpoint ({e}). The previous checkout is intact. Check disk space and retry.")));
        }
        Ok(())
    }

    /// Open a checkout without overwriting a local canvas. Incoming changes
    /// become a reviewable draft based on the last shared checkpoint.
    pub fn open_repository(&self, folder: &Path) -> Result<Opened> {
        let tree = Worktree::discover(folder)?;
        let folder = tree.select(folder)?;
        let id = folder.file_name().and_then(|n| n.to_str()).ok_or_else(|| error("Choose the design folder."))?;
        let dir = tree.directory(id)?;
        if dir.canonicalize().map_err(io)? != folder.canonicalize().map_err(io)? {
            return Err(error("Choose a design inside the repository’s design folder."));
        }
        self.open_checkout(tree, id)
    }

    pub fn open_checkout(&self, tree: Worktree, id: &str) -> Result<Opened> {
        tree.verify()?;
        let dir = tree.directory(id)?;
        if !dir.try_exists().map_err(io)? {
            return Err(error("This branch has no checkpoint for the design. Restore it in Git or connect a draft in History."));
        }
        let (snapshot, fingerprint) = Snapshot::read(&dir)?;
        let main_link = self.repository(id, None)?;
        // A feature may have branched before Main's most recent publish. Using
        // that newer canvas as its base would silently undo later Main edits.
        let common = if let Some(link) = &main_link
            && link.version.is_some()
            && link.tree.branch != tree.branch
            && link.fingerprint.as_ref() != Some(&fingerprint)
        {
            Some(revisions::base_document(&tree.root, &link.tree.branch, id)?)
        } else {
            None
        };
        if fingerprint != snapshot::fingerprint(&dir)? {
            return Err(error("The checkout changed while opening. Try again."));
        }
        tree.verify()?;
        let mut files = Vec::new();
        let result = (|| {
            let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate).map_err(sql("begin Git import"))?;
            let doc = &snapshot.document;
            let draft = if self.revision(id)?.is_none() {
                let now = now_ms();
                tx.execute(
                    "INSERT INTO design (id,user_id,name,shapes,pages,canvas_version,canvas_document,revision,created_at,updated_at)
                    VALUES (?1,?2,?3,'[]','[]',3,?4,0,?5,?5)",
                    params![id, LOCAL_USER, doc.name, doc.to_json(), now],
                )
                .map_err(sql("open Git design"))?;
                None
            } else {
                let (rev, main) = self.live_document(id, None)?;
                if self.repository(id, None)? != main_link {
                    return Err(error("The Git connection changed while opening. Try again."));
                }
                let branches = self.drafts(id)?;
                for target in branches
                    .iter()
                    .filter(|d| matches!(d.status, crate::branches::Status::Active | crate::branches::Status::Proposed))
                    .map(|d| Some(d.id.as_str()))
                    .chain([None])
                {
                    if let Some(link) = self.repository(id, target)?
                        && link.tree == tree
                        && link.fingerprint.as_ref() == Some(&fingerprint)
                    {
                        return Ok(Opened { design: id.into(), draft: target.map(str::to_owned) });
                    }
                }
                if same(&main, doc) && main_link.as_ref().is_none_or(|l| l.tree == tree) {
                    None
                } else {
                    let base = match (common, main_link.and_then(|l| l.version)) {
                        (Some(base), _) => base,
                        (_, Some(v)) => self.version_document(&v)?,
                        (_, None) if same(&main, doc) => (*main).clone(),
                        _ => return Err(error("No shared checkpoint found. Connect Main to its original checkout before importing this branch.")),
                    };
                    let branch = self.create_draft(id, &tree.branch)?;
                    tx.execute(
                        "UPDATE design_draft SET base_canvas_document=?1,canvas_document=?2,base_revision=?3,proposed_name=?6 WHERE id=?4 AND design_id=?5",
                        params![base.to_json(), doc.to_json(), rev, branch.id, id, (base.name != doc.name).then_some(&doc.name)],
                    )
                    .map_err(sql("prepare Git draft"))?;
                    Some(branch.id)
                }
            };
            for (asset, (mime, bytes)) in &snapshot.assets {
                match self.asset_bytes(asset)? {
                    Some((m, b)) if m == *mime && b == *bytes => {}
                    Some(_) => return Err(error(format!("Image {asset} conflicts with an existing image. Assign it a new ID."))),
                    None => self.save_asset(Some(id), asset, asset, mime, bytes, &mut files)?,
                }
            }
            let version = self.repository_version(id, draft.as_deref(), doc)?;
            self.link(id, draft.as_deref(), &Link { tree, version: Some(version), fingerprint: Some(fingerprint) })?;
            tx.commit().map_err(sql("commit Git import"))?;
            self.shared.signal();
            Ok(Opened { design: id.into(), draft })
        })();
        if result.is_err() {
            self.reclaim_asset_files(files.iter().map(String::as_str))?;
        }
        result
    }
}

fn same(left: &Document, right: &Document) -> bool {
    let mut left = left.clone();
    left.metadata.created_at = right.metadata.created_at;
    left.metadata.updated_at = right.metadata.updated_at;
    left.metadata.migrated_from = right.metadata.migrated_from;
    left.metadata.migration_warnings.clone_from(&right.metadata.migration_warnings);
    left == *right
}

#[cfg(test)]
mod tests;
