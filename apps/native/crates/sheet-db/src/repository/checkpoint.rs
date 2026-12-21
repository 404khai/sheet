//! The checkout and SQLite cannot commit atomically. Keep a short-lived
//! recovery record across both renames, including ownership of Git's locks.
use super::{Link, Result, Worktree, current, error, io, sql, text};
use rusqlite::{Connection, OptionalExtension, params};
use std::fs::{self, File, TryLockError};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use tempfile::{NamedTempFile, TempDir};

const LOCKS: [&str; 2] = ["index.lock", "HEAD.lock"];

struct Interrupted {
    name: String,
    tree: Worktree,
    id: String,
    previous: Option<String>,
    installed: String,
}

pub(super) struct Write {
    record: Interrupted,
    git: PathBuf,
    owner: Owner,
}

// A child being spawned can briefly hold another copy of a file descriptor.
// Unlock explicitly so a waiting process needn't wait for the last copy to close.
struct Owner(File);

impl Drop for Owner {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

enum Phase {
    Pending,
    Committed,
    Cleanup,
}

impl Write {
    pub(super) fn begin(conn: &Connection, stage: TempDir, id: &str, expected: &Link, installed: &str) -> Result<Self> {
        if !conn.is_autocommit() {
            return Err(error("Finish the current library operation before writing a Git checkpoint."));
        }
        let git = PathBuf::from(text(&expected.tree.root, &["rev-parse", "--absolute-git-dir"])?);
        let name = stage.path().file_name().and_then(|n| n.to_str()).ok_or_else(|| error("Invalid checkpoint path."))?.to_owned();
        let owner = File::create_new(stage.path().join("owner")).map_err(io)?;
        owner.try_lock().map_err(error)?;
        let root = expected.tree.root.to_str().ok_or_else(|| error("Choose a checkout with a UTF-8 path."))?;
        conn.execute(
            "INSERT INTO git_checkpoint_write (stage,worktree,branch,design_id,previous,installed) VALUES (?1,?2,?3,?4,?5,?6)",
            params![name, root, expected.tree.branch, id, expected.fingerprint, installed],
        )
        .map_err(sql("prepare checkpoint recovery"))?;
        // From here the journal owns the files. Dropping a handle on any
        // error must leave both the backup and our Git locks recoverable.
        let _ = stage.keep();
        let record = Interrupted { name, tree: expected.tree.clone(), id: id.into(), previous: expected.fingerprint.clone(), installed: installed.into() };
        Ok(Self { record, git, owner: Owner(owner) })
    }

    pub(super) fn stage(&self) -> PathBuf {
        self.record.stage()
    }

    pub(super) fn lock(&self) -> Result<()> {
        for name in LOCKS {
            let path = self.git.join(name);
            if self.record.owns(&path)? {
                continue;
            }
            // Also reacquire missing locks on retry. Never adopt a foreign lock.
            let mut file = NamedTempFile::new_in(&self.git).map_err(io)?;
            file.write_all(self.record.name.as_bytes()).map_err(io)?;
            file.persist_noclobber(&path).map_err(|e| match e.error.kind() {
                std::io::ErrorKind::AlreadyExists => error("Git is busy. Wait for the other Git operation to finish and retry."),
                _ => io(e.error),
            })?;
        }
        Worktree::ready(&self.git)
    }

    pub(super) fn mark_committed(&self, tx: &rusqlite::Transaction<'_>) -> Result<()> {
        if tx.execute("UPDATE git_checkpoint_write SET committed=1 WHERE stage=?1", [&self.record.name]).map_err(sql("track installed checkpoint"))? != 1 {
            return Err(error("The Git recovery record changed. Refresh History and retry."));
        }
        Ok(())
    }

    fn reconcile(&self, committed: bool) -> Result<()> {
        let record = &self.record;
        let stage = self.stage();
        let dir = record.tree.directory(&record.id)?;
        let backup = stage.join("previous");
        let next = stage.join(&record.id);
        let conflict =
            || error(format!("The checkout changed during an interrupted write. Review the recovery files in {} before continuing.", stage.display()));
        let before = current(&backup)?;
        let after = current(&next)?;
        if (before.is_some() && before != record.previous) || after.as_ref().is_some_and(|f| f != &record.installed) {
            return Err(conflict());
        }
        if committed {
            if before.is_some() && current(&dir)?.as_ref() != Some(&record.installed) {
                return Err(conflict());
            }
            return Ok(());
        }
        // No directory was moved, or the previous recovery already restored it.
        if before.is_none() && (record.previous.is_some() || after.is_some()) {
            return Ok(());
        }
        self.lock()?;
        record.tree.verify()?;
        if let Some(digest) = current(&dir)? {
            if digest != record.installed || after.is_some() {
                return Err(conflict());
            }
            fs::rename(&dir, &next).map_err(io)?;
            if current(&next)?.as_ref() != Some(&record.installed) {
                return Err(conflict());
            }
        }
        if before.is_some() {
            fs::rename(&backup, &dir).map_err(io)?;
        }
        Ok(())
    }

    pub(super) fn finish(self, conn: &Connection, just_committed: bool) -> Result<()> {
        // Read after locking the owner. A live writer may have completed
        // between listing the journal and taking ownership.
        let Some(phase) = self.record.state(conn)? else { return Ok(()) };
        if !matches!(phase, Phase::Cleanup) {
            match phase {
                Phase::Pending => self.reconcile(false)?,
                Phase::Committed if !just_committed => self.reconcile(true)?,
                _ => {}
            }
            // Cleanup can be interrupted after removing any subset of files,
            // including half of a directory or just one Git lock. Once this
            // transition commits, never attempt another rollback.
            if conn.execute("UPDATE git_checkpoint_write SET cleanup=1 WHERE stage=?1", [&self.record.name]).map_err(sql("begin checkpoint cleanup"))? != 1 {
                return Err(error("The Git recovery record changed. Refresh History and retry."));
            }
        }
        for name in LOCKS {
            let path = self.git.join(name);
            if self.record.owns(&path)? {
                fs::remove_file(path).map_err(io)?;
            }
        }
        let stage = self.stage();
        for folder in [stage.join("previous"), stage.join(&self.record.id)] {
            if folder.try_exists().map_err(io)? {
                fs::remove_dir_all(folder).map_err(io)?;
            }
        }
        fs::remove_file(stage.join("owner")).map_err(io)?;
        drop(self.owner);
        self.record.retire(conn)
    }
}

impl Interrupted {
    fn owns(&self, path: &Path) -> Result<bool> {
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(io(e)),
            Ok(m) if m.is_file() && m.len() == self.name.len() as u64 => Ok(fs::read(path).map_err(io)? == self.name.as_bytes()),
            Ok(_) => Ok(false),
        }
    }

    fn stage(&self) -> PathBuf {
        self.tree.root.join("design").join(&self.name)
    }

    fn state(&self, conn: &Connection) -> Result<Option<Phase>> {
        conn.query_row("SELECT committed,cleanup FROM git_checkpoint_write WHERE stage=?1", [&self.name], |row| {
            Ok(match (row.get::<_, bool>(0)?, row.get::<_, bool>(1)?) {
                (_, true) => Phase::Cleanup,
                (true, false) => Phase::Committed,
                (false, false) => Phase::Pending,
            })
        })
        .optional()
        .map_err(sql("check Git recovery state"))
    }

    fn retire(&self, conn: &Connection) -> Result<()> {
        match fs::remove_dir(self.stage()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
            _ => {}
        }
        conn.execute("DELETE FROM git_checkpoint_write WHERE stage=?1", [&self.name]).map_err(error)?;
        Ok(())
    }

    fn missing_marker(&self, conn: &Connection, dir: &Path) -> Result<()> {
        let Some(phase) = self.state(conn)? else { return Ok(()) };
        let expected = match phase {
            Phase::Cleanup => {
                // An unmounted volume also looks like a missing stage.
                if !self.tree.root.is_dir() {
                    return Err(error("Reconnect the checkout volume to finish Git cleanup."));
                }
                return self.retire(conn);
            }
            Phase::Committed => Some(&self.installed),
            Phase::Pending => self.previous.as_ref(),
        };
        // Older builds could stop after deleting the marker. Only retire a
        // legacy record if all cleanup is complete and the checkout agrees.
        let stage = self.stage();
        let empty = !stage.try_exists().map_err(io)? || fs::read_dir(&stage).map_err(io)?.next().is_none();
        if empty && current(dir)?.as_ref() == expected {
            self.tree.verify()?;
            let git = PathBuf::from(text(&self.tree.root, &["rev-parse", "--absolute-git-dir"])?);
            if !self.owns(&git.join(LOCKS[0]))? && !self.owns(&git.join(LOCKS[1]))? {
                return self.retire(conn);
            }
        }
        Err(error(format!("Check the recovery files in {}. The write marker is missing.", stage.display())))
    }

    fn recover(self, conn: &Connection) -> Result<()> {
        if !self.name.strip_prefix(".sheet-write-").is_some_and(super::safe_key) || !self.id.starts_with("design_") {
            return Err(error("Invalid Git recovery record."));
        }
        let dir = self.tree.directory(&self.id)?;
        let stage = self.stage();
        match stage.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return self.missing_marker(conn, &dir),
            Ok(meta) if meta.is_dir() => {}
            _ => return Err(error("Check the interrupted Git write directory before continuing.")),
        }
        let marker = stage.join("owner");
        match marker.symlink_metadata() {
            Ok(m) if m.is_file() => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return self.missing_marker(conn, &dir),
            _ => return Err(error(format!("Check the recovery files in {}. The write marker is invalid.", stage.display()))),
        }
        let owner = File::options().read(true).write(true).open(&marker).map_err(io)?;
        match owner.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(()),
            Err(TryLockError::Error(e)) => return Err(io(e)),
        }
        let git = PathBuf::from(text(&self.tree.root, &["rev-parse", "--absolute-git-dir"])?);
        Write { record: self, git, owner: Owner(owner) }.finish(conn, false)
    }
}

fn pending(conn: &Connection, root: Option<&str>) -> Result<Vec<Interrupted>> {
    let mut stmt = conn
        .prepare("SELECT stage,worktree,branch,design_id,previous,installed FROM git_checkpoint_write WHERE ?1 IS NULL OR worktree=?1")
        .map_err(sql("read interrupted Git writes"))?;
    stmt.query_map([root], |row| {
        Ok(Interrupted {
            name: row.get(0)?,
            tree: Worktree { root: PathBuf::from(row.get::<_, String>(1)?), branch: row.get(2)? },
            id: row.get(3)?,
            previous: row.get(4)?,
            installed: row.get(5)?,
        })
    })
    .map_err(sql("list interrupted Git writes"))?
    .collect::<rusqlite::Result<_>>()
    .map_err(sql("load interrupted Git writes"))
}

// A missing external volume must not block opening the local library.
pub(crate) fn recover_writes(conn: &Connection) {
    match pending(conn, None) {
        Ok(writes) => {
            for write in writes {
                if let Err(e) = write.recover(conn) {
                    eprintln!("Could not recover an interrupted Git write ({e}).");
                }
            }
        }
        Err(e) => eprintln!("Could not check for interrupted Git writes ({e})."),
    }
}

pub(super) fn recover_checkout(conn: &Connection, tree: &Worktree) -> Result<()> {
    for write in pending(conn, tree.root.to_str())? {
        write.recover(conn)?;
    }
    Ok(())
}
