//! Network operations use a configured remote and an explicit, reviewed
//! commit. Never accept a refspec, URL, or working directory from the agent.
use super::{Link, Result, Status, Worktree, command, error, process::network, text};
use serde_json::{Value, json};
use std::process::Command;

pub struct PullRequest<'a> {
    pub base: &'a str,
    pub title: &'a str,
    pub body: &'a str,
}

impl Worktree {
    pub fn head(&self) -> Result<Option<String>> {
        let output =
            command(&self.root).args(["rev-parse", "--verify", "--quiet", &format!("refs/heads/{}^{{commit}}", self.branch)]).output().map_err(error)?;
        match output.status.code() {
            Some(0) => Ok(Some(String::from_utf8(output.stdout).map_err(error)?.trim().into())),
            Some(1) => Ok(None),
            _ => Err(error("Could not read the connected Git branch. Check the checkout and retry.")),
        }
    }
}

impl Link {
    fn check_remote(&self, id: &str, remote: &str, head: &str) -> Result<()> {
        let git = std::path::PathBuf::from(text(&self.tree.root, &["rev-parse", "--absolute-git-dir"])?);
        Worktree::ready(&git)?;
        if git.join("index.lock").try_exists().map_err(super::io)? {
            return Err(error("Git is busy. Wait for the other Git operation to finish and retry."));
        }
        let (status, remotes) = self.inspect(id)?;
        if !matches!(status, Status::Committed) || self.tree.head()?.as_deref() != Some(head) {
            return Err(error("The saved design must be committed on the expected branch and revision. Check gitStatus before publishing."));
        }
        if remotes.is_empty() {
            return Err(error("No remote is configured. Add a remote in your Git client first."));
        }
        if matches!(remote, "." | "..") || remote.starts_with('-') || remote.contains(['/', ':', '\\']) || !remotes.iter().any(|r| r == remote) {
            return Err(error("Choose a named remote from gitStatus."));
        }
        let urls = text(&self.tree.root, &["remote", "get-url", "--push", "--all", remote])?;
        if urls.lines().count() != 1 {
            return Err(error("Choose a remote with a single push destination."));
        }
        Ok(())
    }

    pub fn push(&self, id: &str, remote: &str, head: &str) -> Result<()> {
        self.check_remote(id, remote, head)?;
        let refspec = format!("{head}:refs/heads/{}", self.tree.branch);
        let mut git = command(&self.tree.root);
        git.args(["push", "--porcelain", "--no-force", "--no-follow-tags", "--recurse-submodules=no", "--", remote, &refspec]);
        network(&mut git, None, "Git could not confirm the push. Check the remote branch and your access before retrying. Your local commit is safe.")?;
        Ok(())
    }

    /// Only offer PR creation for a previously pushed branch. No implicit
    /// push, fork, credential in the response, or fallback to another repo.
    pub fn create_pull_request(&self, id: &str, remote: &str, head: &str, pr: PullRequest<'_>) -> Result<(u64, String)> {
        self.check_remote(id, remote, head)?;
        let root = &self.tree.root;
        let base = format!("refs/heads/{}", pr.base);
        if pr.base == self.tree.branch || pr.base.starts_with('-') || !command(root).args(["check-ref-format", &base]).output().map_err(error)?.status.success()
        {
            return Err(error("Choose a valid base branch different from the branch you pushed."));
        }
        let url = text(root, &["remote", "get-url", remote])?;
        let push = text(root, &["remote", "get-url", "--push", remote])?;
        let repo = github_repo(&url)
            .filter(|name| github_repo(&push) == Some(*name))
            .ok_or_else(|| error("Select a remote that fetches and pushes the same GitHub.com repository over HTTPS or SSH."))?;
        let branch = format!("refs/heads/{}", self.tree.branch);
        let mut git = command(root);
        git.args(["ls-remote", "--refs", "--", remote, &branch, &base]);
        let refs = network(&mut git, None, "Could not verify the remote branches. Check your connection and read access.")?;
        let refs = String::from_utf8(refs).map_err(error)?;
        let find = |name: &str| refs.lines().filter_map(|line| line.split_once('\t')).find(|(_, r)| *r == name).map(|(oid, _)| oid);
        if find(&branch) != Some(head) {
            return Err(error("The remote branch does not match the reviewed commit. Check gitStatus and push or review incoming changes first."));
        }
        match find(&base) {
            None => return Err(error("The base branch does not exist on this remote. Choose an existing branch.")),
            Some(commit) if commit == head => return Err(error("The two branches have the same commit. There is nothing to review.")),
            _ => {}
        }
        let request = json!({"head": self.tree.branch, "base": pr.base, "title": pr.title, "body": pr.body});
        create_pr(github_cli(), repo, &request, head)
    }
}

pub(super) fn github_cli() -> Command {
    // Finder-launched apps may not inherit the user's Homebrew PATH.
    #[cfg(target_os = "macos")]
    if !std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|dir| dir.join("gh").is_file()) {
        for path in ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"] {
            if std::path::Path::new(path).is_file() {
                return Command::new(path);
            }
        }
    }
    Command::new("gh")
}

fn create_pr(mut gh: Command, repo: &str, request: &Value, expected_head: &str) -> Result<(u64, String)> {
    gh.args(["api", "--hostname", "github.com", "--method", "POST", &format!("repos/{repo}/pulls"), "--input", "-"]).env("GH_PROMPT_DISABLED", "1");
    let bytes = network(
        &mut gh,
        Some(request.to_string().into_bytes()),
        "Could not confirm PR creation. Check GitHub for an existing PR and verify sign-in and permissions before retrying.",
    )?;
    let response: Value = serde_json::from_slice(&bytes).map_err(|_| error("Check GitHub before retrying. The PR response was unreadable."))?;
    let number = response["number"].as_u64().filter(|n| *n > 0).ok_or_else(|| error("GitHub returned no PR number. Check the repository before retrying."))?;
    let url = format!("https://github.com/{repo}/pull/{number}");
    if response["head"]["sha"].as_str() != Some(expected_head) {
        return Err(error(format!("GitHub created {url}, but could not confirm the reviewed commit. Inspect the PR before continuing.")));
    }
    Ok((number, url))
}

pub(super) fn github_repo(url: &str) -> Option<&str> {
    let path = ["git@github.com:", "https://github.com/", "ssh://git@github.com/"].into_iter().find_map(|prefix| url.strip_prefix(prefix))?;
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path.split_once('/')?;
    let valid = |s: &str| !matches!(s, "" | "." | "..") && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'));
    (valid(owner) && valid(repo)).then_some(path)
}

#[test]
fn github_targets_exclude_credentials_and_extra_paths() {
    for url in ["git@github.com:team/design.git", "https://github.com/team/design", "ssh://git@github.com/team/design.git"] {
        assert_eq!(github_repo(url), Some("team/design"));
    }
    for url in ["https://github.com.evil.test/a/b", "https://user@github.com/team/repo", "git@github.com:../repo", "git@github.com:a/b/c"] {
        assert!(github_repo(url).is_none());
    }
}

#[cfg(all(test, unix))]
#[test]
fn pr_payload_is_json_on_stdin_and_cli_output_is_scoped() {
    let dir = tempfile::tempdir().expect("temp");
    let mut stub = Command::new("sh");
    stub.current_dir(dir.path()).args([
        "-c",
        r#"
        test "$*" = "api --hostname github.com --method POST repos/team/shop/pulls --input -" || exit 1
        cat > body.json
        echo '{"number":19, "head":{"sha":"reviewed"}, "other":"private"}'
    "#,
        "gh",
    ]);
    let request = json!({"head":"billing","base":"main","title":"Refresh 'payment'","body":"$HOME\n`text`"});
    let result = create_pr(stub, "team/shop", &request, "reviewed").expect("PR");
    assert_eq!(result, (19, "https://github.com/team/shop/pull/19".to_owned()));
    let payload = std::fs::read(dir.path().join("body.json")).expect("payload");
    assert_eq!(serde_json::from_slice::<Value>(&payload).expect("json"), request);
    let mut moved = Command::new("sh");
    moved.args(["-c", r#"cat >/dev/null; echo '{"number":20,"head":{"sha":"moved"}}'"#]);
    let error = create_pr(moved, "team/shop", &request, "reviewed").expect_err("branch moved after preflight");
    assert!(error.to_string().contains("https://github.com/team/shop/pull/20"));
}
