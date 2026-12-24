//! Only return our own diagnostics. Git can print private URLs and paths.
use super::{DbError, error};
use std::process::Output;

pub(super) fn failure(output: &Output, fallback: &str) -> DbError {
    let detail = format!("{}\n{}", String::from_utf8_lossy(&output.stderr), String::from_utf8_lossy(&output.stdout)).to_ascii_lowercase();
    let has = |patterns: &[&str]| patterns.iter().any(|s| detail.contains(s));
    error(if has(&["not a git repository", "must be run in a work tree"]) {
        "Choose a local Git checkout. Clone the repository first if needed."
    } else if has(&["not a symbolic ref", "detached head"]) {
        "Git has no branch checked out. Switch to a local branch first."
    } else if has(&["dubious ownership", "unsafe repository"]) {
        "Git refused this repository. Verify its owner and open a trusted checkout."
    } else {
        fallback
    })
}
