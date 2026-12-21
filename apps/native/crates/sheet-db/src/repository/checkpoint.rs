//! The checkout and SQLite cannot commit atomically. Keep a short-lived
//! recovery record across both renames, including ownership of Git's locks.
use super::{Link, Result, Worktree, current, error, io, sql, text};
use rusqlite::{Connection, OptionalExtension, params};
use std::fs::{self, File, TryLockError};
use std::io::Write as _;
use std::path::PathBuf;
use tempfile::{NamedTempFile, TempDir, TempPath};

const LOCKS: [&str; 2] = ["index.lock", "HEAD.lock"];

pub(super) struct Write {
    name: String,
    // A second Sheet process can open the library during a live write.
    _owner: File,
}

impl Write {
    pub(super) fn begin(conn: &Connection, stage: &TempDir, id: &str, expected: &Link, installed: &str) -> Result<Self> {
        if !conn.is_autocommit() {
            return Err(error("Finish the current library operation before writing a Git checkpoint."));
        }
        let name = stage.path().file_name().and_then(|n| n.to_str()).ok_or_else(|| error("Invalid checkpoint path."))?.to_owned();
        let owner = File::create_new(stage.path().join("owner")).map_err(io)?;
        owner.try_lock().map_err(error)?;
        let root = expected.tree.root.to_str().ok_or_else(|| error("Choose a checkout with a UTF-8 path."))?;
        conn.execute(
            "INSERT INTO git_checkpoint_write (stage,worktree,branch,design_id,previous,installed) VALUES (?1,?2,?3,?4,?5,?6)",
            params![name, root, expected.tree.branch, id, expected.fingerprint, installed],
        )
        .map_err(sql("prepare checkpoint recovery"))?;
        Ok(Self { name, _owner: owner })
    }

    pub(super) fn lock(&self, tree: &Worktree) -> Result<[TempPath; 2]> {
        let git = PathBuf::from(text(&tree.root, &["rev-parse", "--absolute-git-dir"])?);
        let acquire = |name: &str| {
            // Publish a fully marked lock or nothing. Recovery must never
            // mistake an empty lock left by another Git client for our own.
            let path = git.join(name);
            let mut file = NamedTempFile::new_in(&git).map_err(io)?;
            file.write_all(self.name.as_bytes()).map_err(io)?;
            file.persist_noclobber(&path).map_err(|e| match e.error.kind() {
                std::io::ErrorKind::AlreadyExists => error("Git is busy. Wait for the other Git operation to finish and retry."),
                _ => io(e.error),
            })?;
            TempPath::try_from_path(path).map_err(io)
        };
        let locks = [acquire(LOCKS[0])?, acquire(LOCKS[1])?];
        Worktree::ready(&git)?;
        Ok(locks)
    }

    pub(super) fn mark_committed(&self, tx: &rusqlite::Transaction<'_>) -> Result<()> {
        if tx.execute("UPDATE git_checkpoint_write SET committed=1 WHERE stage=?1", [&self.name]).map_err(sql("track installed checkpoint"))? != 1 {
            return Err(error("The Git recovery record changed. Refresh History and retry."));
        }
        Ok(())
    }

    pub(super) fn finish(self, conn: &Connection) -> Result<()> {
        forget(conn, &self.name)
    }
}

fn forget(conn: &Connection, name: &str) -> Result<()> {
    conn.execute("DELETE FROM git_checkpoint_write WHERE stage=?1", [name]).map_err(error)?;
    Ok(())
}

struct Interrupted {
    name: String,
    tree: Worktree,
    id: String,
    previous: Option<String>,
    installed: String,
}

impl Interrupted {
    fn recover(&self, conn: &Connection) -> Result<()> {
        if !self.name.strip_prefix(".sheet-write-").is_some_and(super::safe_key) || !self.id.starts_with("design_") {
            return Err(error("Invalid Git recovery record."));
        }
        let dir = self.tree.directory(&self.id)?;
        let stage = self.tree.root.join("design").join(&self.name);
        match stage.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // A disconnected volume is not evidence that cleanup ran.
                self.tree.verify()?;
                return forget(conn, &self.name);
            }
            Ok(meta) if meta.is_dir() => {}
            _ => return Err(error("Check the interrupted Git write directory before continuing.")),
        }
        let marker = stage.join("owner");
        if !marker.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err(error(format!("Check the recovery files in {}. The write marker is missing or invalid.", stage.display())));
        }
        let owner = File::options().read(true).write(true).open(&marker).map_err(io)?;
        match owner.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(()),
            Err(TryLockError::Error(e)) => return Err(io(e)),
        }
        // An active writer may have finished between listing the journal and
        // taking the lock. Read the decision only after taking ownership.
        let committed: Option<bool> = conn
            .query_row("SELECT committed FROM git_checkpoint_write WHERE stage=?1", [&self.name], |row| row.get(0))
            .optional()
            .map_err(sql("check Git recovery state"))?;
        let Some(committed) = committed else { return Ok(()) };
        let git = PathBuf::from(text(&self.tree.root, &["rev-parse", "--absolute-git-dir"])?);
        let mut ours = Vec::new();
        for name in LOCKS {
            let path = git.join(name);
            if path.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() == self.name.len() as u64) && fs::read(&path).map_err(io)? == self.name.as_bytes() {
                ours.push(TempPath::try_from_path(path).map_err(io)?);
            }
        }
        let backup = stage.join("previous");
        let next = stage.join(&self.id);
        let conflict =
            || error(format!("The checkout changed during an interrupted write. Review the recovery files in {} before continuing.", stage.display()));
        let before = current(&backup)?;
        let after = current(&next)?;
        if (before.is_some() && before != self.previous) || after.as_ref().is_some_and(|f| f != &self.installed) {
            return Err(conflict());
        }
        // When only one lock was acquired no files could have moved. After
        // commit only the old backup and the lock files need cleaning up.
        if committed && before.is_some() && current(&dir)?.as_ref() != Some(&self.installed) {
            return Err(conflict());
        }
        if !committed && (before.is_some() || (self.previous.is_none() && after.is_none())) {
            if ours.len() != LOCKS.len() {
                return Err(conflict());
            }
            self.tree.verify()?;
            if let Some(digest) = current(&dir)? {
                if digest != self.installed || after.is_some() {
                    return Err(conflict());
                }
                fs::rename(&dir, &next).map_err(io)?;
                if current(&next)?.as_ref() != Some(&self.installed) {
                    return Err(conflict());
                }
            }
            if before.is_some() {
                fs::rename(&backup, &dir).map_err(io)?;
            }
        }
        for folder in [&backup, &next] {
            if folder.try_exists().map_err(io)? {
                fs::remove_dir_all(folder).map_err(io)?;
            }
        }
        drop(ours);
        drop(owner);
        fs::remove_file(marker).map_err(io)?;
        fs::remove_dir(stage).map_err(io)?;
        forget(conn, &self.name)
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
