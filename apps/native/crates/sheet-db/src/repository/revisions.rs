//! Read committed blobs, without checking out a revision, executing filters
//! from the repository or following symlinks from a pull request.
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::Stdio;

use super::projects::FOLDER;
use super::{Result, Snapshot, error, safe_key, snapshot::MAX_BYTES};

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = super::command(root).arg("--literal-pathspecs").args(args).output().map_err(error)?;
    if !output.status.success() {
        return Err(error(format!("Git {} failed. Fetch both branches and their history, then retry.", args[0])));
    }
    Ok(output.stdout)
}

fn commit(root: &Path, name: &str) -> Result<String> {
    let bytes = git(root, &["rev-parse", "--verify", "--end-of-options", &format!("{name}^{{commit}}")])?;
    Ok(String::from_utf8(bytes).map_err(error)?.trim().into())
}

type Side = Option<Snapshot>;

/// Calls `review` with every design that `head` changed since it left `base`.
pub fn compare(root: &Path, base: &str, head: &str, mut review: impl FnMut(Side, Side) -> Result<()>) -> Result<()> {
    // Git pathspecs are relative to the caller's working directory. CI can
    // run on a detached HEAD, so resolve only the root, not the local branch.
    let directory = super::text(root, &["rev-parse", "--show-toplevel"])?;
    let root = Path::new(&directory);
    let base = commit(root, base)?;
    let head = commit(root, head)?;
    let common = String::from_utf8(git(root, &["merge-base", &base, &head])?).map_err(error)?;
    let common = common.trim();
    let changed = git(root, &["diff", "--name-only", "-z", "--no-renames", "--no-ext-diff", "--no-textconv", common, &head, "--", &format!("{FOLDER}/")])?;
    let folders: BTreeSet<_> = changed
        .split(|&b| b == 0)
        .filter_map(|path| {
            let (folder, _) = std::str::from_utf8(path).ok()?.strip_prefix(FOLDER)?.strip_prefix('/')?.split_once('/')?;
            (!folder.starts_with('.')).then(|| format!("{FOLDER}/{folder}"))
        })
        .collect();
    let mut removed = BTreeMap::new();
    let mut present = Vec::new();
    for folder in &folders {
        let before = header_id(root, common, folder)?;
        let after = header_id(root, &head, folder)?;
        if let Some(id) = after.clone() {
            present.push((folder, id));
        }
        if before.is_some() && before != after {
            removed.insert(before.unwrap_or_default(), folder);
        }
    }
    for (folder, id) in present {
        // A renamed design is the same ID in another folder.
        let before = if header_id(root, common, folder)?.as_ref() == Some(&id) { Some(folder) } else { removed.remove(&id) };
        let before = before.map(|f| read(root, common, f)).transpose()?.flatten();
        review(before, read(root, &head, folder)?)?;
    }
    for folder in removed.into_values() {
        review(read(root, common, folder)?, None)?;
    }
    Ok(())
}

/// The ID of the design committed at `path`, or `None` without a readable one.
pub(super) fn header_id(root: &Path, rev: &str, path: &str) -> Result<Option<String>> {
    let mut header = Vec::new();
    visit(root, rev, path, |key| key == "document.json", |_, bytes| {
        header = bytes;
        Ok(())
    })?;
    let header: Option<serde_json::Value> = serde_json::from_slice(&header).ok();
    Ok(header.as_ref().and_then(|h| h.get("id")?.as_str()).filter(|id| safe_key(id) && id.starts_with("design_")).map(str::to_owned))
}

pub(super) fn read(root: &Path, rev: &str, path: &str) -> Result<Option<Snapshot>> {
    let mut files = BTreeMap::new();
    let ours = |key: &str| super::projects::JSON.contains(&key) || key.starts_with("assets/") || (key.starts_with("frames/") && key.ends_with(".json"));
    let found = visit(root, rev, path, ours, |key, bytes| {
        files.insert(key.to_owned(), bytes);
        Ok(())
    })?;
    if !found {
        return Ok(None);
    }
    Snapshot::from_files(Path::new(path), files).map(Some)
}

fn visit(root: &Path, rev: &str, path: &str, wanted: impl Fn(&str) -> bool, mut file: impl FnMut(&str, Vec<u8>) -> Result<()>) -> Result<bool> {
    let prefix = format!("{path}/");
    let listing = git(root, &["ls-tree", "-rz", rev, "--", &prefix])?;
    let invalid = || error(format!("Invalid Git entry or symbolic link in {prefix}."));
    let mut entries = Vec::new();
    for entry in listing.split(|&b| b == 0).filter(|s| !s.is_empty()) {
        let Ok(entry) = std::str::from_utf8(entry) else { continue };
        let (meta, name) = entry.split_once('\t').ok_or_else(invalid)?;
        let Some(key) = name.strip_prefix(&prefix).filter(|key| wanted(key)) else { continue };
        let (mode, oid) = meta.split_once(" blob ").ok_or_else(invalid)?;
        if !matches!(mode, "100644" | "100755") || oid.is_empty() || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        entries.push((key, oid));
    }
    if entries.is_empty() {
        return Ok(false);
    }
    if entries.len() > sheet_model::MAX_NODES * 2 + 4 {
        return Err(error("Too many files in one design."));
    }
    let mut child = super::command(root).args(["cat-file", "--batch"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(error)?;
    let result = (|| {
        let mut input = child.stdin.take().ok_or_else(|| error("Git input unavailable."))?;
        let mut output = BufReader::new(child.stdout.take().ok_or_else(|| error("Git output unavailable."))?);
        let mut budget = MAX_BYTES;
        for (key, oid) in entries {
            writeln!(input, "{oid}").map_err(error)?;
            let mut line = String::new();
            output.read_line(&mut line).map_err(error)?;
            let size: usize = line.trim().strip_prefix(&format!("{oid} blob ")).ok_or_else(invalid)?.parse().map_err(error)?;
            budget = budget.checked_sub(size as u64).ok_or_else(|| error("Design exceeds 512 MiB."))?;
            let mut bytes = vec![0; size];
            output.read_exact(&mut bytes).map_err(error)?;
            let mut newline = [0];
            output.read_exact(&mut newline).map_err(error)?;
            if newline != [b'\n'] {
                return Err(invalid());
            }
            file(key, bytes)?;
        }
        Ok(())
    })();
    let status = child.wait().map_err(error)?;
    result?;
    if !status.success() {
        return Err(error("Could not read Git objects. Fetch the complete design and try again."));
    }
    Ok(true)
}
