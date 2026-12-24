//! Switching and creating branches, the only things Sheet asks Git to change.
use std::path::{Path, PathBuf};

use super::projects::{Scope, git_dir};
use super::{Result, command, error, process};
use crate::Db;

const LIMIT: usize = 20;

/// The checked-out branch, read from `HEAD` without starting Git.
pub fn current(root: &Path) -> Option<String> {
    let head = std::fs::read_to_string(git_dir(root)?.join("HEAD")).ok()?;
    let name = head.trim().strip_prefix("ref: refs/heads/")?;
    // A reftable repository keeps a placeholder here.
    (name != ".invalid").then(|| name.to_owned())
}

/// Local branches, then remote ones without a local copy, latest commit first.
pub fn list(root: &Path) -> Result<Vec<String>> {
    let output = command(root).args(["for-each-ref", "--sort=-committerdate", "--format=%(refname)", "refs/heads", "refs/remotes"]).output()
        .map_err(|e| error(format!("Could not start Git ({e}). Install Git to switch branches.")))?;
    if !output.status.success() {
        return Err(process::failure(&output, "Git could not list the branches. Check the repository and try again."));
    }
    let refs = String::from_utf8_lossy(&output.stdout);
    let local = refs.lines().filter_map(|r| r.strip_prefix("refs/heads/"));
    let remote = refs.lines().filter_map(|r| r.strip_prefix("refs/remotes/")?.split_once('/')).map(|(_, name)| name).filter(|n| *n != "HEAD");
    let mut names = current(root).into_iter().collect::<Vec<_>>();
    for name in local.chain(remote) {
        if !names.iter().any(|n| n == name) {
            names.push(name.to_owned());
        }
    }
    names.truncate(LIMIT);
    Ok(names)
}

/// Starts branch `name` here and switches to it. Files and uncommitted changes stay as they are.
pub fn create(root: &Path, name: &str) -> Result<()> {
    let start = |e| error(format!("Could not start Git ({e}). Install Git to create a branch."));
    let valid = command(root).args(["check-ref-format", &format!("refs/heads/{name}")]).status().map_err(start)?.success();
    if !valid || name.starts_with('-') || name == "HEAD" {
        return Err(error("Git does not allow that name. Use letters, numbers, dashes and slashes."));
    }
    let output = command(root).args(["switch", "--quiet", "-c", name]).output().map_err(start)?;
    if output.status.success() {
        return Ok(());
    }
    Err(if String::from_utf8_lossy(&output.stderr).contains("already exists") {
        error(format!("{name} already exists. Choose another name or switch to it."))
    } else {
        refused(&output, name)
    })
}

fn refused(output: &std::process::Output, name: &str) -> crate::DbError {
    let detail = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
    if detail.contains("would be overwritten") {
        error(format!("Your uncommitted changes conflict with {name}. Commit or discard them in Git, then switch."))
    } else if detail.contains("already used by worktree") || detail.contains("already checked out") {
        error(format!("{name} is open in another worktree."))
    } else if detail.contains("cannot switch branch while") || detail.contains("resolve your current index") {
        error("Git is in the middle of a merge or rebase. Finish it, then switch.")
    } else if detail.contains("index.lock") {
        error("Another Git command is running. Try again when it finishes.")
    } else {
        process::failure(output, "Git could not switch branches. Try it in your Git client to see why.")
    }
}

impl Db {
    /// Writes pending edits to the files, switches the project's checkout and
    /// loads what the branch has. Git refuses when that would lose changes.
    pub fn switch_branch(&self, root: &Path, name: &str) -> Result<()> {
        if name.is_empty() || name.starts_with('-') {
            return Err(error("Choose a branch."));
        }
        self.sync_projects(Scope::Edits)?;
        {
            let _lock = self.project_lock()?;
            if self.has_unwritten(root)? {
                return Err(error("Some edits have not reached the files yet. Check History for the reason, then switch."));
            }
            let output = command(root).args(["switch", "--quiet", "--guess", name]).output().map_err(|e| error(format!("Could not start Git ({e}). Install Git to switch branches.")))?;
            if !output.status.success() {
                return Err(refused(&output, name));
            }
        }
        self.sync_projects(Scope::Everything)?;
        Ok(())
    }

    fn has_unwritten(&self, root: &Path) -> Result<bool> {
        for id in self.edited()? {
            if self.design_files(&id)?.is_some_and(|f| f.root == PathBuf::from(root)) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{commit, fixture, frame, git, insert};
    use super::*;

    #[test]
    fn switching_writes_edits_first_and_loads_the_other_branch() {
        let (_tmp, root, db, id) = fixture();
        git(&root, &["switch", "-q", "-c", "try"]);
        insert(&db, &id, frame("Help"));
        db.sync_projects(Scope::Edits).expect("sync");
        commit(&root, "Add help");
        let nodes = |db: &Db| db.current_design(&id).expect("design").1.nodes.len();
        assert_eq!(nodes(&db), 2);
        db.switch_branch(&root, "main").expect("switch");
        assert_eq!((current(&root).as_deref(), nodes(&db)), (Some("main"), 1));
        assert_eq!(list(&root).expect("list"), ["main", "try"]);

        insert(&db, &id, frame("Unwritten"));
        db.switch_branch(&root, "try").expect("new files do not conflict");
        assert_eq!(nodes(&db), 3, "uncommitted work follows, as in Git");
    }

    #[test]
    fn a_new_branch_starts_here_with_uncommitted_work() {
        let (_tmp, root, db, id) = fixture();
        insert(&db, &id, frame("Idea"));
        db.sync_projects(Scope::Edits).expect("sync");
        create(&root, "try/idea").expect("create");
        assert_eq!(current(&root).as_deref(), Some("try/idea"));
        assert_eq!(db.uncommitted(&root).expect("status"), [id.clone()].into());
        assert!(create(&root, "main").expect_err("taken").to_string().contains("already exists"));
        for name in ["", "-f", "a b", "a..b", "HEAD"] {
            assert!(create(&root, name).expect_err(name).to_string().contains("does not allow"));
        }
        commit(&root, "Idea");
        assert!(db.uncommitted(&root).expect("status").is_empty());
    }

    #[test]
    fn remote_branches_follow_local_ones_once() {
        let (_tmp, root, _db, _id) = fixture();
        git(&root, &["branch", "feat/pay"]);
        for name in ["main", "feat/pay", "feat/ship"] {
            git(&root, &["update-ref", &format!("refs/remotes/origin/{name}"), "HEAD"]);
        }
        git(&root, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        assert_eq!(list(&root).expect("list"), ["main", "feat/pay", "feat/ship"]);
    }

    #[test]
    fn a_conflicting_switch_changes_nothing() {
        let (_tmp, root, db, id) = fixture();
        git(&root, &["switch", "-q", "-c", "try"]);
        db.rename(&id, "Payment").expect("rename");
        db.sync_projects(Scope::Edits).expect("sync");
        commit(&root, "Rename");
        db.switch_branch(&root, "main").expect("switch");
        let file = root.join("designs/checkout/document.json");
        let text = std::fs::read_to_string(&file).expect("file").replace("Checkout", "Till");
        std::fs::write(&file, &text).expect("edit");
        let refusal = db.switch_branch(&root, "try").expect_err("conflict").to_string();
        assert!(refusal.contains("uncommitted changes conflict"), "{refusal}");
        assert_eq!(current(&root).as_deref(), Some("main"));
        assert_eq!(std::fs::read_to_string(&file).expect("file"), text);
        assert!(db.switch_branch(&root, "--detach").is_err());
    }
}
