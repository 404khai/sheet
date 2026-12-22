//! Network operations use a configured remote and an explicit, reviewed
//! commit. Never accept a refspec, URL, or working directory from the agent.
use super::{Link, Publication, Result, Status, Worktree, command, error, process::network, text};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

/// A remote name can be retargeted after review, and passing its expanded URL
/// directly applies Git's rewrite rules again. Use a fresh, command-local name
/// with an explicit pushurl (disables pushInsteadOf) and an exact, single-pass
/// insteadOf match. The reviewed URL is the result, never the input, of rewriting.
fn routed_command(root: &Path, destination: &str) -> Result<(Command, String)> {
    let route = sheet_model::new_id("sheet");
    let mut git = command(root);
    // A config key can contain '=' in a local path. Keep the key and value
    // separate, preserving settings supplied by the parent process.
    let count = std::env::var("GIT_CONFIG_COUNT").unwrap_or_default();
    let slot = if count.is_empty() { 0 } else { count.parse::<u32>().map_err(|_| error("Invalid Git configuration count."))? };
    let total = slot.checked_add(1).ok_or_else(|| error("Too many Git configuration entries."))?;
    git.env("GIT_CONFIG_COUNT", total.to_string())
        .env(format!("GIT_CONFIG_KEY_{slot}"), format!("url.{destination}.insteadOf"))
        .env(format!("GIT_CONFIG_VALUE_{slot}"), &route)
        .args(["-c", &format!("remote.{route}.url={route}"), "-c", &format!("remote.{route}.pushurl={route}")]);
    Ok((git, route))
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
    pub(super) fn check_remote(&self, id: &str, remote: &str, head: &str) -> Result<String> {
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
        Ok(urls)
    }

    pub(super) fn send(&self, publication: &Publication) -> Result<Option<(u64, String)>> {
        if publication.pr.is_some() {
            return self.create_pull_request(publication).map(Some);
        }
        let mut git = self.push_command(publication)?;
        network(&mut git, None, "Git could not confirm the push. Check the remote branch and your access before retrying. Your local commit is safe.")?;
        Ok(None)
    }

    fn push_command(&self, publication: &Publication) -> Result<Command> {
        if self.target_id()? != publication.target {
            return Err(error("The Git destination changed. Check gitStatus again before pushing."));
        }
        let (mut git, route) = routed_command(&self.tree.root, &publication.destination)?;
        if let Some(login) = &publication.github_login {
            git.args(["-c", "credential.https://github.com.helper=", "-c", github_helper(), "-c", &format!("credential.https://github.com.username={login}")]);
        }
        let refspec = format!("{}:refs/heads/{}", publication.head, publication.branch);
        git.args(["push", "--porcelain", "--no-force", "--no-follow-tags", "--recurse-submodules=no", "--", &route, &refspec]);
        Ok(git)
    }

    /// Only offer PR creation for a previously pushed branch. No implicit
    /// push, fork, credential in the response, or fallback to another repo.
    fn create_pull_request(&self, publication: &Publication) -> Result<(u64, String)> {
        let pr = publication.pr.as_ref().ok_or_else(|| error("Missing pull request details."))?;
        let head = publication.head.as_str();
        let repo = github_repo(&publication.destination).ok_or_else(|| error("Choose a GitHub.com repository."))?;
        let login = publication.github_login.as_deref().ok_or_else(|| error("Review the GitHub account before opening a draft."))?;
        let gh = draft_client(github_cli, login)?;
        self.verify_pr_refs(&publication.remote, repo, head, &pr.base)?;
        // GitHub resolves the branch at creation. A concurrent update must never open a ready PR.
        let request = json!({"head": self.tree.branch, "base": pr.base, "title": pr.title, "body": pr.body, "draft": true});
        create_pr(gh, repo, &request, head, login)
    }

    fn verify_pr_refs(&self, remote: &str, repo: &str, head: &str, base: &str) -> Result<()> {
        let root = &self.tree.root;
        let base = format!("refs/heads/{base}");
        let branch = format!("refs/heads/{}", self.tree.branch);
        // Fetch and push can use different credentials and protocols.
        let fetch = text(root, &["remote", "get-url", remote])?;
        if github_repo(&fetch) != Some(repo) {
            return Err(error("The Git fetch destination changed. Check gitStatus before opening a draft."));
        }
        let (mut git, route) = routed_command(root, &fetch)?;
        git.args(["ls-remote", "--refs", "--", &route, &branch, &base]);
        let refs = network(&mut git, None, "Could not verify the remote branches. Check your connection and read access.")?;
        let refs = String::from_utf8(refs).map_err(error)?;
        let find = |name: &str| refs.lines().filter_map(|line| line.split_once('\t')).find(|(_, r)| *r == name).map(|(oid, _)| oid);
        if find(&branch) != Some(head) {
            return Err(error("The remote branch does not match the reviewed commit. Check gitStatus and push or review incoming changes first."));
        }
        match find(&base) {
            None => Err(error("The base branch does not exist on this remote. Choose an existing branch.")),
            Some(commit) if commit == head => Err(error("The two branches have the same commit. There is nothing to review.")),
            _ => Ok(()),
        }
    }
}

pub(super) fn github_login() -> Result<String> {
    login_for(github_cli())
}

fn login_for(mut gh: Command) -> Result<String> {
    gh.args(["api", "--hostname", "github.com", "user", "--jq", ".login"]).env("GH_PROMPT_DISABLED", "1");
    let bytes = network(&mut gh, None, "Could not check your GitHub account. Sign in with gh auth login and retry.")?;
    let login = std::str::from_utf8(&bytes).unwrap_or("").trim();
    if login.is_empty() || !login.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) {
        return Err(error("Could not verify the GitHub login. Check your account and retry."));
    }
    Ok(login.into())
}

// Verify and submit with one credential, even if the active gh account
// changes between the requests. Never put the credential in argv or SQLite.
fn draft_client(cli: impl Fn() -> Command, login: &str) -> Result<Command> {
    let mut auth = cli();
    auth.args(["auth", "token", "--hostname", "github.com"]).env("GH_PROMPT_DISABLED", "1");
    let unavailable = "Could not access the GitHub credential. Sign in with gh auth login and retry.";
    let bytes = network(&mut auth, None, unavailable)?;
    let token = std::str::from_utf8(&bytes).map_err(|_| error(unavailable))?.trim();
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(error(unavailable));
    }
    let authenticated = || {
        let mut gh = cli();
        gh.env("GH_TOKEN", token);
        gh
    };
    if login_for(authenticated())? != login {
        return Err(error("The GitHub account changed. Review the new account before opening a draft."));
    }
    Ok(authenticated())
}

pub(super) fn github_helper() -> &'static str {
    match github_cli().get_program().to_str() {
        Some("/opt/homebrew/bin/gh") => "credential.https://github.com.helper=!/opt/homebrew/bin/gh auth git-credential",
        Some("/usr/local/bin/gh") => "credential.https://github.com.helper=!/usr/local/bin/gh auth git-credential",
        _ => "credential.https://github.com.helper=!gh auth git-credential",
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

fn create_pr(mut gh: Command, repo: &str, request: &Value, expected_head: &str, login: &str) -> Result<(u64, String)> {
    gh.args(["api", "--hostname", "github.com", "--method", "POST", &format!("repos/{repo}/pulls"), "--input", "-"]).env("GH_PROMPT_DISABLED", "1");
    let bytes = network(
        &mut gh,
        Some(request.to_string().into_bytes()),
        "Could not confirm PR creation. Check GitHub for an existing PR and verify sign-in and permissions before retrying.",
    )?;
    let response: Value = serde_json::from_slice(&bytes).map_err(|_| error("Check GitHub before retrying. The PR response was unreadable."))?;
    let number = response["number"].as_u64().filter(|n| *n > 0).ok_or_else(|| error("GitHub returned no PR number. Check the repository before retrying."))?;
    let url = format!("https://github.com/{repo}/pull/{number}");
    if response["head"]["sha"].as_str() != Some(expected_head) || response["draft"] != true || response["user"]["login"] != login {
        return Err(error(format!("GitHub created {url}, but the commit, author or draft status could not be verified. Inspect it before continuing.")));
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
fn dispatch_keeps_the_reviewed_url_when_remote_and_rewrites_change_after_the_last_check() {
    let (tmp, db, id, _) = super::tests::fixture();
    let root = tmp.path();
    let link = db.repository(&id, None).expect("main").expect("linked");
    let head = db.commit_repository(&id, None, &link).expect("initial");
    let git = |args: &[&str]| text(root, args).expect("git");
    let approved = "approved = destination.git";
    git(&["init", "-q", "--bare", approved]);
    git(&["init", "-q", "--bare", "other.git"]);
    git(&["remote", "add", "origin", "./other.git"]);
    git(&["remote", "set-url", "--push", "origin", &format!("./{approved}")]);
    let request = link.publication("Agent", &id, None, "origin", &head, None).expect("review");
    let mut dispatch = link.push_command(&request).expect("prepared");
    git(&["remote", "set-url", "--push", "origin", "./other.git"]);
    git(&["config", "url../other.git.insteadOf", &request.destination]);
    git(&["config", "url../other.git.pushInsteadOf", "sheet"]);
    assert!(link.push_command(&request).is_err(), "a new attempt needs review");
    network(&mut dispatch, None, "push").expect("dispatch");
    assert_eq!(text(&root.join(approved), &["rev-parse", "refs/heads/main"]).expect("approved"), head);
    assert!(text(&root.join("other.git"), &["branch", "--list"]).expect("other").is_empty());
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
fn draft_verifies_the_named_fetch_route_with_a_separate_push_protocol() {
    let (tmp, db, id, _) = super::tests::fixture();
    let root = tmp.path();
    let link = db.repository(&id, None).expect("main").expect("linked");
    db.commit_repository(&id, None, &link).expect("initial");
    let git = |args: &[&str]| text(root, args).expect("git");
    git(&["branch", "base"]);
    git(&["commit", "--allow-empty", "-qm", "Next"]);
    let head = git(&["rev-parse", "HEAD"]);
    git(&["remote", "add", "origin", "git@github.com:team/shop.git"]);
    git(&["remote", "set-url", "--push", "origin", "https://github.com/team/shop.git"]);
    git(&["config", "protocol.https.allow", "never"]);
    git(&["config", "core.sshCommand", "sh -c 'exec git upload-pack .'"]);
    git(&["config", "ssh.variant", "simple"]);
    link.verify_pr_refs("origin", "team/shop", &head, "base").expect("read via SSH");
    assert!(link.verify_pr_refs("origin", "team/other", &head, "base").is_err());
}

#[cfg(all(test, unix))]
#[test]
fn draft_uses_the_verified_credential_even_if_the_active_account_changes() {
    let dir = tempfile::tempdir().expect("temp");
    let cli = || {
        let mut stub = Command::new("sh");
        stub.current_dir(dir.path()).env_remove("GH_TOKEN").args([
            "-c",
            r#"
            case "$*" in
                'auth token --hostname github.com') cat active ;;
                'api --hostname github.com user --jq .login')
                    echo "$GH_TOKEN"
                    echo switched > active ;;
                'api --hostname github.com --method POST repos/team/shop/pulls --input -')
                    cat > request
                    test "$GH_TOKEN" = studio || exit 1
                    echo '{"number":19,"head":{"sha":"reviewed"},"user":{"login":"studio"},"draft":true}' ;;
                *) exit 1 ;;
            esac
            "#,
            "gh",
        ]);
        stub
    };
    std::fs::write(dir.path().join("active"), "studio").expect("initial");
    let gh = draft_client(cli, "studio").expect("verified");
    assert!(draft_client(cli, "studio").is_err(), "reject an unapproved account before POST");
    assert!(!dir.path().join("request").exists());
    create_pr(gh, "team/shop", &json!({"draft":true}), "reviewed", "studio").expect("approved account");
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
        echo '{"number":19, "head":{"sha":"reviewed"}, "user":{"login":"studio"}, "draft":true, "other":"private"}'
    "#,
        "gh",
    ]);
    let request = json!({"head":"billing","base":"main","title":"Refresh 'payment'","body":"$HOME\n`text`","draft":true});
    let result = create_pr(stub, "team/shop", &request, "reviewed", "studio").expect("PR");
    assert_eq!(result, (19, "https://github.com/team/shop/pull/19".to_owned()));
    let payload = std::fs::read(dir.path().join("body.json")).expect("payload");
    assert_eq!(serde_json::from_slice::<Value>(&payload).expect("json"), request);
    let mut moved = Command::new("sh");
    moved.args(["-c", r#"cat >/dev/null; echo '{"number":20,"draft":true,"user":{"login":"studio"},"head":{"sha":"moved"}}'"#]);
    let error = create_pr(moved, "team/shop", &request, "reviewed", "studio").expect_err("branch moved after preflight");
    assert!(error.to_string().contains("https://github.com/team/shop/pull/20"));
}
