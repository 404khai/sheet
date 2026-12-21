//! Build a commit object without moving HEAD. Git hooks see an isolated
//! index. Only the exact verified tree can reach the branch transaction.
use super::{CheckoutLock, Result, Worktree, command, error, fs, io, process, revisions, text};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::Stdio;

pub(super) fn create(lock: &CheckoutLock, tree: &Worktree, id: &str, message: &str, expected: &str) -> Result<String> {
    let path = format!("design/{id}");
    let mut stage = tempfile::Builder::new().prefix("sheet-commit-").tempdir_in(&lock.dir).map_err(io)?;
    let isolated = stage.path().join("index");
    let index = lock.dir.join("index");
    let prepared = stage.path().join("prepared");
    let run = |target: &Path, args: &[&str], fallback: &str| {
        let output = command(&tree.root).env("GIT_INDEX_FILE", target).env("GIT_EDITOR", ":").args(args).output().map_err(io)?;
        if !output.status.success() {
            return Err(process::failure(&output, fallback));
        }
        Ok(output.stdout)
    };
    let head = tree.head()?;
    run(&isolated, &["read-tree", head.as_deref().unwrap_or("--empty")], "Git could not read the starting commit.")?;
    run(&isolated, &["add", "-A", "--", &path], "Git could not stage the design. Check ignore rules and permissions.")?;
    let write_tree = || {
        let bytes = run(&isolated, &["write-tree"], "Git could not prepare the design commit.")?;
        Ok::<_, super::DbError>(String::from_utf8(bytes).map_err(error)?.trim().to_owned())
    };
    let staged = write_tree()?;
    if revisions::fingerprint(&tree.root, &staged, id)? != expected {
        return Err(error("The staged design differs from the saved version. Check for edits or Git filters before committing."));
    }
    if let Some(parent) = &head
        && text(&tree.root, &["rev-parse", &format!("{parent}^{{tree}}")])? == staged
    {
        return Err(error("This checkpoint is already committed. Refresh History."));
    }

    let hook = |args: &[&str]| run(&isolated, args, "A Git hook stopped the commit. Check the hooks and your Git installation.").map(|_| ());
    hook(&["hook", "run", "--ignore-missing", "pre-commit"])?;
    let msg = stage.path().join("COMMIT_EDITMSG");
    fs::write(&msg, format!("{}\n", message.trim_end())).map_err(io)?;
    let msg = msg.to_str().ok_or_else(|| error("Choose a checkout with a UTF-8 path."))?;
    hook(&["hook", "run", "--ignore-missing", "prepare-commit-msg", "--", msg, "message"])?;
    hook(&["hook", "run", "--ignore-missing", "commit-msg", "--", msg])?;
    if write_tree()? != staged {
        return Err(error("A Git hook changed the staged files. Review the changes before committing. The branch and original index are unchanged."));
    }
    if fs::read_to_string(msg).map_err(io)?.trim().is_empty() {
        return Err(error("The Git commit message is empty. Give the version a name and try again."));
    }
    let mut args = vec!["commit-tree", &staged, "-F", msg];
    if let Some(parent) = &head {
        args.extend(["-p", parent]);
    }
    // Unlike git commit, commit-tree requires an explicit signing flag.
    if text(&tree.root, &["config", "--bool", "--default", "false", "--get", "commit.gpgsign"])? == "true" {
        args.push("-S");
    }
    let bytes = run(&isolated, &args, "Git could not create the commit. Check your author and signing settings.")?;
    let commit = std::str::from_utf8(&bytes).map_err(error)?.trim();
    if commit.len() != staged.len()
        || !commit.bytes().all(|b| b.is_ascii_hexdigit())
        || text(&tree.root, &["rev-parse", &format!("{commit}^{{tree}}")])? != staged
    {
        return Err(error("Git produced an unexpected commit. The branch and original index are unchanged."));
    }
    // Keep a separate backup for a rejected ref transaction. The index.lock
    // sentinel remains in place even when installing the prepared index.
    let backup = stage.path().join("original");
    if index.try_exists().map_err(io)? {
        if !index.symlink_metadata().map_err(io)?.is_file() {
            return Err(error("Git needs a regular index file. Check the checkout."));
        }
        fs::copy(&index, &backup).map_err(io)?;
        fs::copy(&backup, &prepared).map_err(io)?;
    } else {
        run(&prepared, &["read-tree", "--empty"], "Git could not initialize the index.")?;
    }
    run(&prepared, &["reset", "-q", &staged, "--", &path], "Git could not prepare the index. Check the repository and try again.")?;
    if !lock.index.try_exists().map_err(io)? {
        return Err(error("The Git index lock disappeared. Check the checkout before committing."));
    }
    advance(tree, head.as_deref(), commit, &mut stage, &index)?;
    if hook(&["hook", "run", "--ignore-missing", "post-commit"]).is_err() {
        return Err(error(format!("Git created {commit}, but the post-commit hook failed. Check the hook before pushing.")));
    }
    Ok(commit.to_owned())
}

fn advance(tree: &Worktree, head: Option<&str>, commit: &str, stage: &mut tempfile::TempDir, index: &Path) -> Result<()> {
    let branch = format!("refs/heads/{}", tree.branch);
    let update = match head {
        Some(old) => format!("update {branch} {commit} {old}"),
        None => format!("create {branch} {commit}"),
    };
    let mut child = command(&tree.root)
        .args(["update-ref", "--stdin", "-m", "commit: Sheet design checkpoint"])
        .env("GIT_INDEX_FILE", stage.path().join("index"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(io)?;
    let mut installed = false;
    let result = (|| {
        // An explicit transaction aborts on EOF. Prepare locks the destination
        // and checks the expected parent before we replace the user's index.
        let mut input = child.stdin.take().ok_or_else(|| error("Git input unavailable."))?;
        let mut output = BufReader::new(child.stdout.take().ok_or_else(|| error("Git output unavailable."))?);
        writeln!(input, "start\noption no-deref\n{update}\nprepare").map_err(io)?;
        for expected in ["start: ok", "prepare: ok"] {
            let mut line = String::new();
            output.read_line(&mut line).map_err(io)?;
            if line.trim_end() != expected {
                return Err(error("Git refused the branch update. Check the current branch and reference hooks. The original index is unchanged."));
            }
        }
        tree.verify()?;
        fs::rename(stage.path().join("prepared"), index).map_err(io)?;
        installed = true;
        writeln!(input, "commit").map_err(io)?;
        let mut line = String::new();
        output.read_line(&mut line).map_err(io)?;
        if line.trim_end() != "commit: ok" {
            return Err(error("Git did not confirm the branch update. Refresh History before retrying."));
        }
        Ok(())
    })();
    let status = child.wait();
    if !installed {
        return result;
    }
    if status.is_ok_and(|s| s.success()) && result.is_ok() {
        return Ok(());
    }
    // A failed acknowledgement is ambiguous. Never undo a completed commit
    // or discard the original index when Git's outcome cannot be established.
    match tree.head() {
        Ok(actual) if actual.as_deref() == Some(commit) => Ok(()),
        Ok(actual) if actual.as_deref() == head => {
            let original = stage.path().join("original");
            let restore = original.try_exists().and_then(|exists| if exists { fs::rename(&original, index) } else { fs::remove_file(index) });
            if let Err(e) = restore {
                stage.disable_cleanup(true);
                return Err(error(format!(
                    "Git did not advance the branch. Could not restore the index ({e}). Check the recovery files in {}.",
                    stage.path().display()
                )));
            }
            Err(error("Git could not advance the branch. The original index was restored. Check the branch and reference hooks."))
        }
        _ => {
            stage.disable_cleanup(true);
            Err(error(format!("Git may have created {commit}. Check the branch and the index backup in {} before retrying.", stage.path().display())))
        }
    }
}
