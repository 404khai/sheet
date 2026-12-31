//! Designs a merge, cherry-pick or rebase left with conflict markers. Both sides are read
//! from their commits and merged as documents; only the design's files are written.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use sheet_model::Document;
use sheet_model::merge::{Side, merge};

use super::projects::{FOLDER, git_dir};
use super::{Result, Snapshot, command, error, revisions, snapshot, text};
use crate::Db;

/// What the design becomes with either side's value wherever both changed the same thing.
pub struct Conflict {
    /// The checked-out branch, then the one coming in.
    pub names: [String; 2],
    pub outcomes: [Snapshot; 2],
    /// The lines collided but the changes do not, so both outcomes are the same.
    pub settled: bool,
    commits: Commits,
    /// Where each side has the design, and its images there. After two renames Git leaves both folders.
    folders: [(String, BTreeSet<String>); 2],
}

type Images = BTreeMap<String, (String, Arc<[u8]>)>;

#[derive(PartialEq, Eq)]
struct Commits {
    base: Option<String>,
    ours: String,
    theirs: String,
}

/// The commits Git is putting together. `None` when it is not in the middle of that.
fn commits(root: &Path) -> Result<Option<Commits>> {
    let Some(dir) = git_dir(root) else { return Ok(None) };
    let Some(head) = ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REBASE_HEAD"].into_iter().find(|h| dir.join(h).is_file()) else { return Ok(None) };
    let ours = text(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let theirs = text(root, &["rev-parse", "--verify", &format!("{head}^{{commit}}")])?;
    let parent = format!("{theirs}^");
    let base = if head == "MERGE_HEAD" { ["merge-base", &ours, &theirs] } else { ["rev-parse", "--verify", &parent] };
    Ok(Some(Commits { base: text(root, &base).ok(), ours, theirs }))
}

/// The branch at `commit`, or the commit's subject.
fn name(root: &Path, commit: &str) -> Result<String> {
    let refs = text(root, &["for-each-ref", "--count=1", "--format=%(refname:short)", "--points-at", commit, "refs/heads", "refs/remotes"])?;
    if refs.is_empty() { text(root, &["log", "-1", "--format=%s", commit]) } else { Ok(refs) }
}

/// Design `id` as `rev` has it, in `folder` or wherever it was then.
pub(super) fn find(root: &Path, rev: &str, folder: &str, id: &str) -> Result<Option<(String, Snapshot)>> {
    let here = format!("{FOLDER}/{folder}");
    let output = command(root).args(["ls-tree", "-dz", "--name-only", rev, "--", &format!("{FOLDER}/")]).output().map_err(error)?;
    let listing = String::from_utf8_lossy(&output.stdout);
    for path in std::iter::once(here.as_str()).chain(listing.split('\0').filter(|p| !p.is_empty() && *p != here)) {
        if revisions::header_id(root, rev, path)?.as_deref() == Some(id) {
            let folder = path.rsplit('/').next().unwrap_or_default().to_owned();
            return Ok(revisions::read(root, rev, path)?.map(|s| (folder, s)));
        }
    }
    Ok(None)
}

/// The images of both sides, and whether they fit together. One that both replaced is `keep`'s.
fn images(base: &Images, [ours, theirs]: [&Images; 2], keep: Side) -> (Images, bool) {
    let same = |a: &(String, Arc<[u8]>), b: &(String, Arc<[u8]>)| snapshot::same_image((&a.0, &a.1), (&b.0, &b.1));
    let mut settled = true;
    let mut merged = ours.clone();
    for (id, image) in theirs {
        let theirs_wins = match ours.get(id) {
            None => true,
            Some(mine) if same(mine, image) || base.get(id).is_some_and(|was| same(was, image)) => false,
            Some(mine) if base.get(id).is_some_and(|was| same(was, mine)) => true,
            Some(_) => {
                settled = false;
                keep == Side::Branch
            }
        };
        if theirs_wins {
            merged.insert(id.clone(), image.clone());
        }
    }
    (merged, settled)
}

fn outcome(base: &Snapshot, sides: [&Snapshot; 2], keep: Side) -> Result<(Snapshot, bool)> {
    // A branch that upgraded the files stays upgraded.
    let format = sides[0].format.max(sides[1].format);
    let [ours, theirs] = sides.map(|s| &s.document);
    let (mut assets, fit) = images(&base.assets, sides.map(|s| &s.assets), keep);
    let base = &base.document;
    let first = merge(base, ours, theirs, &BTreeMap::new());
    let settled = first.as_ref().is_ok_and(|m| m.conflicts.is_empty());
    let merged = first.and_then(|m| merge(base, ours, theirs, &m.conflicts.into_iter().map(|c| (c.id, keep)).collect()));
    let kept = if keep == Side::Main { sides[0] } else { sides[1] };
    let document = merged.ok().map(|m| m.document).filter(|d| snapshot::validate(d).is_ok());
    // Changes that do not fit together leave one side as a whole.
    if document.is_none() {
        assets.extend(kept.assets.clone());
    }
    Ok((Snapshot { document: document.clone().unwrap_or_else(|| kept.document.clone()), assets, images: BTreeSet::new(), format }, settled && fit && document.is_some()))
}

impl Db {
    /// Both ways to finish the merge for design `id`.
    pub fn conflict(&self, id: &str) -> Result<Conflict> {
        let files = self.design_files(id)?.ok_or_else(|| error("This design is not in a project."))?;
        let folder = files.folder.as_deref().unwrap_or_default();
        let root = &files.root;
        let commits = commits(root)?.ok_or_else(|| error("Git is not in the middle of a merge. Remove the conflict markers from the files."))?;
        let side = |rev: &str| find(root, rev, folder, id)?.ok_or_else(|| error("One side does not have this design. Resolve its files in Git."));
        let ((our_folder, ours), (their_folder, theirs)) = (side(&commits.ours)?, side(&commits.theirs)?);
        let base = commits.base.as_deref().map(|rev| find(root, rev, folder, id)).transpose()?.flatten();
        let base = base.map_or_else(|| Snapshot { document: Document::empty(id, "", 0.), assets: Images::new(), images: BTreeSet::new(), format: 1 }, |(_, s)| s);
        let (main, settled) = outcome(&base, [&ours, &theirs], Side::Main)?;
        let (branch, _) = outcome(&base, [&ours, &theirs], Side::Branch)?;
        Ok(Conflict { names: [name(root, &commits.ours)?, name(root, &commits.theirs)?], outcomes: [main, branch], settled, commits, folders: [(our_folder, ours.images), (their_folder, theirs.images)] })
    }

    /// Writes one outcome to the design's files. Committing the merge stays with Git.
    pub fn resolve_conflict(&self, id: &str, conflict: &Conflict, keep: usize) -> Result<()> {
        let root = self.design_files(id)?.ok_or_else(|| error("This design is not in a project."))?.root;
        let Some(outcome) = conflict.outcomes.get(keep) else { return Err(error("Choose a side.")) };
        if commits(&root)?.as_ref() != Some(&conflict.commits) {
            return Err(error("The merge changed meanwhile. Open the conflict again."));
        }
        self.settle_files(id, outcome, &conflict.folders)
    }
}

#[cfg(test)]
mod tests;
