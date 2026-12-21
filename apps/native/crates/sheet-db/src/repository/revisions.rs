//! Compare committed blobs, without checking out either revision, executing
//! filters from the repository or following symlinks from a pull request.
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::Stdio;

use super::{Result, Snapshot, error, safe_key, snapshot::MAX_BYTES};

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = super::command(root).args(args).output().map_err(error)?;
    if !output.status.success() {
        return Err(error(format!("Git {} failed. Fetch both branches and their history, then retry.", args[0])));
    }
    Ok(output.stdout)
}

fn commit(root: &Path, name: &str) -> Result<String> {
    let bytes = git(root, &["rev-parse", "--verify", "--end-of-options", &format!("{name}^{{commit}}")])?;
    Ok(String::from_utf8(bytes).map_err(error)?.trim().into())
}

pub(super) fn base_document(root: &Path, branch: &str, id: &str) -> Result<sheet_model::Document> {
    let base = commit(root, &format!("refs/heads/{branch}"))?;
    let common = String::from_utf8(git(root, &["merge-base", &base, "HEAD"])?).map_err(error)?;
    read(root, common.trim(), id)?
        .map(|s| s.document)
        .ok_or_else(|| error("This design has no common Git checkpoint. Merge the design’s original commit into the branch first."))
}

pub fn compare(root: &Path, base: &str, head: &str, mut review: impl FnMut(Option<Snapshot>, Option<Snapshot>) -> Result<()>) -> Result<()> {
    // Git pathspecs are relative to the caller's working directory. CI can
    // run on a detached HEAD, so resolve only the root, not the local branch.
    let directory = super::text(root, &["rev-parse", "--show-toplevel"])?;
    let root = Path::new(&directory);
    let base = commit(root, base)?;
    let head = commit(root, head)?;
    let common = String::from_utf8(git(root, &["merge-base", &base, &head])?).map_err(error)?;
    let common = common.trim();
    let paths = git(root, &["diff", "--name-only", "-z", "--no-renames", "--no-ext-diff", "--no-textconv", common, &head, "--", "design/"])?;
    let ids: BTreeSet<_> = paths
        .split(|&b| b == 0)
        .filter_map(|path| {
            let id = std::str::from_utf8(path).ok()?.strip_prefix("design/")?.split_once('/')?.0;
            (id.starts_with("design_") && safe_key(id)).then_some(id)
        })
        .collect();
    for id in ids {
        review(read(root, common, id)?, read(root, &head, id)?)?;
    }
    Ok(())
}

fn read(root: &Path, rev: &str, id: &str) -> Result<Option<Snapshot>> {
    let prefix = format!("design/{id}/");
    let listing = git(root, &["ls-tree", "-rz", rev, "--", &prefix])?;
    if listing.is_empty() {
        return Ok(None);
    }
    let mut child = super::command(root).args(["cat-file", "--batch"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(error)?;
    let result = (|| {
        let mut input = child.stdin.take().ok_or_else(|| error("Git input unavailable."))?;
        let mut output = BufReader::new(child.stdout.take().ok_or_else(|| error("Git output unavailable."))?);
        let mut files = BTreeMap::new();
        let mut budget = MAX_BYTES;
        for entry in listing.split(|&b| b == 0).filter(|s| !s.is_empty()) {
            let invalid = || error(format!("Invalid Git entry or symbolic link in {prefix}."));
            let (meta, name) = std::str::from_utf8(entry).map_err(error)?.split_once('\t').ok_or_else(invalid)?;
            let oid = meta.strip_prefix("100644 blob ").filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit())).ok_or_else(invalid)?;
            let key = name.strip_prefix(&prefix).ok_or_else(invalid)?;
            writeln!(input, "{oid}").map_err(error)?;
            let mut line = String::new();
            output.read_line(&mut line).map_err(error)?;
            let size: usize = line.trim().strip_prefix(&format!("{oid} blob ")).ok_or_else(invalid)?.parse().map_err(error)?;
            budget = budget.checked_sub(size as u64).ok_or_else(|| error("Design exceeds 512 MiB."))?;
            if files.len() >= sheet_model::MAX_NODES * 2 + 4 {
                return Err(error("Too many files in one design."));
            }
            let mut bytes = vec![0; size];
            output.read_exact(&mut bytes).map_err(error)?;
            let mut newline = [0];
            output.read_exact(&mut newline).map_err(error)?;
            if newline != [b'\n'] || files.insert(key.to_owned(), bytes).is_some() {
                return Err(invalid());
            }
        }
        Ok(files)
    })();
    let status = child.wait().map_err(error)?;
    let files = result?;
    if !status.success() {
        return Err(error("Could not read Git objects. Fetch the complete design and try again."));
    }
    Snapshot::from_files(Path::new(id), files).map(Some)
}
