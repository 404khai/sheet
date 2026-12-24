//! Watches by polling file stamps: it survives branch switches, replaced
//! folders and network disks on every platform without a watcher dependency.
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{FOLDER, Scope};
use crate::Db;

/// Lets a burst of edits, or a tool saving several files, settle into one pass.
const SETTLE: Duration = Duration::from_millis(200);
const ACTIVE: Duration = Duration::from_millis(400);
const IDLE: Duration = Duration::from_millis(1000);

/// Keeps project files and the library in sync until dropped.
pub struct SyncWorker {
    stop: Arc<AtomicBool>,
}

impl Drop for SyncWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn stamp(roots: &[PathBuf]) -> u64 {
    fn visit(dir: &Path, depth: u8, out: &mut Vec<(PathBuf, u64, Option<std::time::SystemTime>)>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            // Not `Path::metadata`: a link must not lead out of the project.
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() && depth > 0 {
                out.push((entry.path(), 0, None));
                visit(&entry.path(), depth - 1, out);
            } else if meta.is_file() {
                out.push((entry.path(), meta.len(), meta.modified().ok()));
            }
        }
    }
    let mut files = Vec::new();
    for root in roots {
        visit(&root.join(FOLDER), 2, &mut files);
    }
    files.sort();
    let mut hash = DefaultHasher::new();
    roots.hash(&mut hash);
    files.hash(&mut hash);
    hash.finish()
}

impl SyncWorker {
    pub fn start(path: &Path) -> Result<Self, crate::DbError> {
        let db = Db::open_worker(path)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name("sheet-projects".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || run(&db, &stopped))
            .map_err(super::error)?;
        Ok(Self { stop })
    }
}

fn run(db: &Db, stop: &AtomicBool) {
    let mut synced = None;
    let mut version = None;
    let mut busy_until = Instant::now();
    while !stop.load(Ordering::Acquire) {
        let generation = db.edit_generation();
        let roots: Vec<_> = db.projects().unwrap_or_default().into_iter().map(|p| p.root).collect();
        let mut again = false;
        if !roots.is_empty() {
            let seen = stamp(&roots);
            let edits = (generation, db.data_version());
            let scope = if synced != Some(seen) { Some(Scope::Everything) } else { (version != Some(edits)).then_some(Scope::Edits) };
            if let Some(scope) = scope {
                std::thread::sleep(SETTLE);
                if scope == Scope::Everything && stamp(&roots) != seen {
                    continue;
                }
                match db.sync_projects(scope) {
                    Ok(retry) => again = retry,
                    Err(e) => {
                        if !e.is_busy() {
                            eprintln!("Sheet could not sync project files ({e}). Retrying.");
                        }
                        again = true;
                    }
                }
                busy_until = Instant::now() + Duration::from_secs(30);
                // Our own writes move the stamp too; one extra scan confirms them.
                synced = (!again && scope == Scope::Everything).then_some(seen).or(if scope == Scope::Edits { synced } else { None });
                version = (!again).then_some(edits);
            }
        }
        let wait = if again || Instant::now() < busy_until { ACTIVE } else { IDLE };
        db.wait_for_edit(generation, wait);
    }
}
