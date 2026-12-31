//! Design files in a project folder, and what Git knows about them. Only
//! `projects` writes files, and `driver` the one that Git hands it. Sheet never stages, commits or pushes.
pub mod branch;
pub mod conflict;
pub mod driver;
pub mod history;
mod process;
pub mod projects;
pub mod revisions;
mod snapshot;
pub use snapshot::Snapshot;

use sheet_model::Document;
use std::path::Path;
use std::process::Command;

use crate::DbError;

type Result<T> = std::result::Result<T, DbError>;
fn error(e: impl std::fmt::Display) -> DbError {
    DbError::Invalid(e.to_string())
}

fn safe_key(id: &str) -> bool {
    !id.is_empty() && id.len() <= 150 && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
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
        .env("GIT_NO_REPLACE_OBJECTS", "1")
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

fn same(left: &Document, right: &Document) -> bool {
    let mut left = left.clone();
    left.metadata.created_at = right.metadata.created_at;
    left.metadata.updated_at = right.metadata.updated_at;
    left.metadata.migrated_from = right.metadata.migrated_from;
    left.metadata.migration_warnings.clone_from(&right.metadata.migration_warnings);
    left == *right
}

#[cfg(test)]
pub(crate) mod tests;
