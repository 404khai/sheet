//! Where a shared design stands in Git, read apart from edits so Git never holds one up.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

use sheet_db::repository::history::{self, Changes, Stamps};
use sheet_db::repository::projects::FOLDER;
use sheet_model::guest::Commit;

use super::*;

const EVERY: Duration = Duration::from_millis(500);

/// What Git's answer was read from. While none of it moves, the answer stands.
#[derive(Default)]
pub(super) struct Seen {
    git_dir: PathBuf,
    from: Option<(PathBuf, Stamps, Files, Option<String>)>,
}

type Files = BTreeMap<PathBuf, (u64, Option<SystemTime>, std::fs::Permissions)>;

fn files(dir: &Path) -> Files {
    let mut out = Files::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(path) = pending.pop() {
        for entry in std::fs::read_dir(dir.join(&path)).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            let relative = path.join(entry.file_name());
            if meta.is_dir() && !meta.is_symlink() {
                pending.push(relative);
            } else {
                out.insert(relative, (meta.len(), meta.modified().ok(), meta.permissions()));
            }
        }
    }
    out
}

impl State {
    pub(super) fn follow_git(&self, db: &Db) {
        while !self.stopped.load(Ordering::Acquire) {
            self.wait_for_guests();
            for design in self.viewed() { design.refresh_git(db); }
            // A guest who just joined doesn't wait for the next look.
            drop(self.streams.1.wait_timeout(lock(&self.streams.0), EVERY));
        }
    }
}

impl Design {
    pub(super) fn refresh_git(&self, db: &Db) {
        let id = &self.target.design;
        let Ok(place) = db.design_files(id) else { return };
        let mut seen = lock(&self.git);
        let git = match place.filter(|f| !f.missing).and_then(|f| Some((f.root, f.folder?))) {
            None => {
                *seen = Seen::default();
                Git::default()
            }
            Some((root, folder)) => {
                let dir = root.join(FOLDER).join(&folder);
                if seen.from.as_ref().is_none_or(|(at, ..)| *at != dir) { seen.git_dir = root.join(".git"); }
                // Stamps first: a commit made during the read is picked up by the next look.
                let (stamps, files) = (history::stamps(&seen.git_dir), files(&dir));
                let head = if seen.git_dir.is_dir() { history::resolved_head(&root).ok().flatten() } else { None };
                let from = Some((dir, stamps, files, head));
                if seen.from == from { return; }
                // A failed read keeps the last answer. Git is often busy for a moment.
                let Ok(read) = history::read(&root, &folder, id) else { return };
                seen.from = from;
                match read {
                    None => Git::default(),
                    Some(history) => {
                        // A linked worktree's folder is elsewhere, so look once more from there.
                        if seen.git_dir != history.git_dir { seen.git_dir = history.git_dir; }
                        Git {
                            branch: history.branch,
                            uncommitted: history.changes == Changes::Uncommitted,
                            commits: history.commits.into_iter().map(|c| Commit {
                                id: c.hash.chars().take(7).collect(), subject: c.subject, author: c.author, at_ms: c.at_ms,
                            }).collect(),
                        }
                    }
                }
            }
        };
        drop(seen);
        let mut scene = lock(&self.scene);
        if *scene.git == git { return; }
        scene.git = Arc::new(git);
        scene.turn += 1;
        drop(scene);
        self.changed.notify_all();
    }
}
