//! The branch a project has checked out.
use std::path::Path;

use super::projects::git_dir;

/// The checked-out branch, read from `HEAD` without starting Git.
pub fn current(root: &Path) -> Option<String> {
    let head = std::fs::read_to_string(git_dir(root)?.join("HEAD")).ok()?;
    let name = head.trim().strip_prefix("ref: refs/heads/")?;
    // A reftable repository keeps a placeholder here.
    (name != ".invalid").then(|| name.to_owned())
}
