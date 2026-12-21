//! GitHub discovery and lightweight, library-owned checkouts. Remote names
//! are data, never shell fragments, local paths or credential-bearing URLs.
use super::{
    Db, Link, Result, Worktree, command, error, io,
    process::network,
    remote::{github_cli, github_repo},
    text,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repository {
    pub name_with_owner: String,
    pub is_private: bool,
    is_archived: bool,
    is_disabled: bool,
    viewer_permission: Option<String>,
}

impl Repository {
    pub fn restriction(&self) -> Option<&'static str> {
        if self.is_archived {
            Some("Archived")
        } else if self.is_disabled {
            Some("Disabled")
        } else if !matches!(self.viewer_permission.as_deref(), Some("WRITE" | "MAINTAIN" | "ADMIN")) {
            Some("Read only")
        } else {
            None
        }
    }
}

pub struct Page {
    pub login: String,
    pub repositories: Vec<Repository>,
    pub next: Option<String>,
}

fn graphql(query: &str, variables: Value) -> Result<Value> {
    let mut gh = github_cli();
    gh.args(["api", "--hostname", "github.com", "graphql", "--input", "-"]).env("GH_PROMPT_DISABLED", "1");
    let data = json!({"query":query, "variables":variables}).to_string().into_bytes();
    let bytes = network(&mut gh, Some(data), "Could not load GitHub repositories. Sign in with gh auth login and retry.")?;
    let response: Value = serde_json::from_slice(&bytes).map_err(|_| error("Could not read the GitHub response. Refresh repositories."))?;
    if response.get("errors").is_some() {
        return Err(error("GitHub could not return this repository. Check your account and access."));
    }
    Ok(response)
}

pub fn github_page(cursor: Option<&str>) -> Result<Page> {
    // Request only the fields needed for the picker. A separate call per page
    // lets the editor display results immediately and stop after dismissal.
    let response = graphql(
        r#"query($cursor:String) {
        viewer {
            login
            repositories(first:100, after:$cursor, affiliations:[OWNER,COLLABORATOR,ORGANIZATION_MEMBER], orderBy:{field:PUSHED_AT,direction:DESC}) {
                nodes { nameWithOwner viewerPermission isPrivate isArchived isDisabled }
                pageInfo { hasNextPage endCursor }
            }
        }
    }"#,
        json!({"cursor":cursor}),
    )?;
    parse_page(response, cursor)
}

fn parse_page(response: Value, cursor: Option<&str>) -> Result<Page> {
    #[derive(Deserialize)]
    struct Repositories {
        nodes: Vec<Repository>,
        #[serde(rename = "pageInfo")]
        info: Value,
    }
    let malformed = || error("GitHub returned an incomplete repository list. Refresh and try again.");
    let viewer = &response["data"]["viewer"];
    let login = viewer["login"].as_str().filter(|s| !s.is_empty()).ok_or_else(malformed)?.to_owned();
    let Repositories { nodes: repositories, info } = Repositories::deserialize(&viewer["repositories"]).map_err(|_| malformed())?;
    let next = if info["hasNextPage"].as_bool().ok_or_else(malformed)? {
        Some(info["endCursor"].as_str().filter(|s| !s.is_empty() && Some(*s) != cursor).ok_or_else(malformed)?.to_owned())
    } else {
        None
    };
    Ok(Page { login, repositories, next })
}

pub struct Remote {
    url: String,
    name: String,
    account: Option<String>,
}

impl Remote {
    pub fn github(login: &str, repo: &Repository) -> Result<Self> {
        if repo.restriction().is_some() {
            return Err(error("Choose a repository where you have write access."));
        }
        let mut remote = Self::parse(&format!("https://github.com/{}.git", repo.name_with_owner))?;
        remote.account = Some(login.into());
        Ok(remote)
    }

    pub fn parse(input: &str) -> Result<Self> {
        let invalid = || error("Paste an HTTPS or Git SSH repository URL without credentials, query parameters or a branch path.");
        let input = input.trim().trim_end_matches('/');
        let url = if input.starts_with("github.com/") { format!("https://{input}") } else { input.to_owned() };
        let (host, path) = if let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("ssh://git@")) {
            rest.split_once('/').ok_or_else(invalid)?
        } else {
            url.strip_prefix("git@").and_then(|s| s.split_once(':')).ok_or_else(invalid)?
        };
        let component = |s: &str| {
            !matches!(s, "" | "." | "..")
                && !s.starts_with('-')
                && s.len() <= 150
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        };
        let name = path.rsplit('/').next().ok_or_else(invalid)?;
        let name = name.strip_suffix(".git").unwrap_or(name);
        if url.len() > 2048
            || !host.split('.').all(component)
            || !path.contains('/')
            || !path.split('/').all(component)
            || !component(name)
            || name.eq_ignore_ascii_case(".git")
            || (host.eq_ignore_ascii_case("github.com") && github_repo(&url).is_none())
        {
            return Err(invalid());
        }
        let name = name.to_owned();
        let url = if url.starts_with("https://github.com/") && !url.ends_with(".git") { format!("{url}.git") } else { url };
        Ok(Self { name, url, account: None })
    }

    fn check_account(&self, login: Option<&str>) -> Result<()> {
        let (owner, name) = github_repo(&self.url).and_then(|path| path.split_once('/')).ok_or_else(|| error("Choose a GitHub repository."))?;
        let response = graphql(
            r#"query($owner:String!, $name:String!) {
            viewer { login }
            repository(owner:$owner, name:$name) { nameWithOwner viewerPermission isPrivate isArchived isDisabled }
        }"#,
            json!({"owner":owner,"name":name}),
        )?;
        if login.is_some_and(|login| response["data"]["viewer"]["login"] != login) {
            return Err(error("Your GitHub account changed. Refresh the list and select a repository again."));
        }
        let repo: Repository = serde_json::from_value(response["data"]["repository"].clone())
            .map_err(|_| error("This GitHub repository is missing or inaccessible. Refresh the list."))?;
        if !repo.name_with_owner.eq_ignore_ascii_case(&format!("{owner}/{name}")) {
            return Err(error("The GitHub repository moved. Refresh the list before connecting."));
        }
        if repo.restriction().is_some() {
            return Err(error("This repository is read only for your GitHub account. Refresh the list or request write access."));
        }
        Ok(())
    }

    fn prepare(&self, parent: &Path) -> Result<std::path::PathBuf> {
        if self.account.is_some() {
            self.check_account(self.account.as_deref())?;
        }
        let key = format!("{:x}", Sha256::digest(self.url.as_bytes()));
        let folder = parent.join(&key[..24]);
        fs::create_dir_all(&folder).map_err(io)?;
        let root = folder.join(&self.name);
        if root.try_exists().map_err(io)? {
            if !root.symlink_metadata().map_err(io)?.is_dir() {
                return Err(error("The saved checkout must be a directory without symlinks. Choose a local checkout."));
            }
            let tree = Worktree::discover(&root)?;
            if tree.root.canonicalize().map_err(io)? != root.canonicalize().map_err(io)?
                || text(&root, &["remote", "get-url", "origin"])? != self.url
                || text(&root, &["remote", "get-url", "--push", "--all", "origin"])? != self.url
            {
                return Err(error("The saved checkout moved or its remote changed. Choose a local folder to reconnect."));
            }
            drop(super::CheckoutLock::acquire(&tree)?);
            self.verify_access(&tree)?;
            return Ok(root);
        }
        // Stage on the same volume. Failures and timeouts leave neither a
        // partial checkout nor a link in the library.
        let stage = tempfile::Builder::new().prefix(".clone-").tempdir_in(&folder).map_err(io)?;
        let work = stage.path().join("checkout");
        self.clone_into(&folder, &work)?;
        fs::rename(work, &root).map_err(io)?;
        Ok(root)
    }

    fn clone_into(&self, folder: &Path, work: &Path) -> Result<()> {
        let mut git = command(folder);
        git.args(["clone", "--quiet", "--depth=1", "--no-tags", "--filter=blob:none", "--no-checkout"]);
        if self.url.starts_with("https://github.com/") {
            // Use the CLI's credential helper only for GitHub on this checkout.
            // Never copy a token into a URL, config file or command argument.
            let gh = github_cli();
            let helper = match gh.get_program().to_str() {
                Some("/opt/homebrew/bin/gh") => "!/opt/homebrew/bin/gh auth git-credential",
                Some("/usr/local/bin/gh") => "!/usr/local/bin/gh auth git-credential",
                _ => "!gh auth git-credential",
            };
            if self.account.is_some() {
                git.args(["--config", "credential.https://github.com.helper="]);
            }
            git.args(["--config", &format!("credential.https://github.com.helper={helper}")]);
        }
        git.arg("--").arg(&self.url).arg(work);
        network(&mut git, None, "Could not clone the repository. Check its URL, your access and available disk space.")?;
        let tree = Worktree::discover(work)?;
        network(
            command(work).args(["sparse-checkout", "set", "--no-cone", "/design/"]),
            None,
            "Could not set up a sparse checkout. Update Git or choose a local folder.",
        )?;
        if tree.head()?.is_some() {
            network(command(work).args(["read-tree", "-mu", "HEAD"]), None, "Could not download the design files. Check your connection and disk space.")?;
        }
        self.verify_access(&tree)
    }

    fn verify_access(&self, tree: &Worktree) -> Result<()> {
        if self.account.is_some() {
            return Ok(());
        }
        if tree.head()?.is_none() {
            if github_repo(&self.url).is_some() {
                return self.check_account(None);
            }
            return Err(error("This repository is empty. Make its first commit in Git or choose a local checkout."));
        }
        // Pasted URLs also work without gh. Ask the server to check the
        // branch without sending commits or updating any references.
        let dest = format!("HEAD:refs/heads/{}", tree.branch);
        let mut git = command(&tree.root);
        git.args(["push", "--dry-run", "--porcelain", "--no-force", "--no-follow-tags", "--recurse-submodules=no", "--", "origin", &dest]);
        network(&mut git, None, "Could not verify write access. Check your Git credentials and the remote branch.")?;
        Ok(())
    }
}

impl Db {
    pub fn connect_remote(&self, id: &str, draft: Option<&str>, remote: &Remote) -> Result<Link> {
        let parent = self.database_path().and_then(Path::parent).ok_or_else(|| error("Open a saved library before connecting to a remote repository."))?;
        let previous = self.repository(id, draft)?;
        let root = remote.prepare(&parent.join("repositories"))?;
        self.connect_checkout(id, draft, &root, previous)
    }
}

#[cfg(test)]
mod tests;
