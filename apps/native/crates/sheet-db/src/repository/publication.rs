//! A client can request publication. Only the desktop and interactive CLI can approve it.
use super::{
    Db, LOCAL_USER, Link, Result, command,
    connect::Remote,
    error, now_ms, params,
    remote::{github_login, github_repo},
    sql, text,
};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub base: String,
    pub title: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Publication {
    pub agent: String,
    pub design: String,
    pub draft: Option<String>,
    pub checkout: String,
    pub branch: String,
    pub head: String,
    pub remote: String,
    pub destination: String,
    pub github_login: Option<String>,
    pub pr: Option<PullRequest>,
    pub(super) target: String,
    version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicationReview {
    pub id: String,
    pub expires: i64,
    pub request: Publication,
}

impl Publication {
    pub fn identity(&self) -> String {
        match &self.github_login {
            Some(login) => format!("@{login} on GitHub"),
            None if self.destination.starts_with("https://") => "Git credential helper".into(),
            None if self.destination.starts_with("git@") || self.destination.starts_with("ssh://") => "Git SSH credentials".into(),
            None => "Local Git repository".into(),
        }
    }

    pub fn scope(&self) -> &'static str {
        if self.pr.is_some() {
            "GitHub opens a draft from the live branch. It can move during creation. Check the commit before marking it ready."
        } else {
            "This shares the branch history, including code, up to the commit shown."
        }
    }
}

impl Link {
    /// Include effective push URLs, but never return credential-bearing URLs to an MCP client.
    pub fn target_id(&self) -> Result<String> {
        let root = &self.tree.root;
        let routes = text(root, &["remote", "-v"])?;
        let dir = text(root, &["rev-parse", "--absolute-git-dir"])?;
        let mut hash = Sha256::new();
        let checkout = root.to_str().ok_or_else(|| error("Choose a checkout with a UTF-8 path."))?;
        for part in [checkout, &dir, &self.tree.branch, &routes] {
            hash.update(part);
            hash.update([0]);
        }
        Ok(format!("{:x}", hash.finalize()))
    }

    pub fn publication(&self, agent: &str, design: &str, draft: Option<&str>, remote: &str, head: &str, pr: Option<PullRequest>) -> Result<Publication> {
        let root = &self.tree.root;
        let url = self.check_remote(design, remote, head)?;
        let github = github_repo(&url);
        if let Some(request) = &pr {
            if request.base == self.tree.branch
                || request.base.starts_with('-')
                || !command(root).args(["check-ref-format", &format!("refs/heads/{}", request.base)]).output().map_err(error)?.status.success()
            {
                return Err(error("Choose a valid base branch different from the branch you pushed."));
            }
            if github.is_none() || github_repo(&text(root, &["remote", "get-url", remote])?) != github {
                return Err(error("Select a remote that fetches and pushes the same GitHub.com repository over HTTPS or SSH."));
            }
        }
        let github_login = if pr.is_some() || (github.is_some() && url.starts_with("https://")) { Some(github_login()?) } else { None };
        let destination = if Remote::parse(&url).is_ok() && (url.starts_with("https://") || url.starts_with("git@") || url.starts_with("ssh://")) {
            url
        } else if !url.contains("://") && !url.contains("::") && !url.contains('@') {
            root.join(&url)
                .canonicalize()
                .map_err(|_| error("The remote repository is missing or inaccessible. Check its address and your access."))?
                .to_str()
                .ok_or_else(|| error("Choose a remote with a UTF-8 path."))?
                .to_owned()
        } else {
            return Err(error("Use a named Git remote with an HTTPS or Git SSH URL without embedded credentials."));
        };
        Ok(Publication {
            agent: agent.into(),
            design: design.into(),
            draft: draft.map(str::to_owned),
            checkout: root.display().to_string(),
            branch: self.tree.branch.clone(),
            head: head.into(),
            remote: remote.into(),
            destination,
            github_login,
            pr,
            target: self.target_id()?,
            version: self.version.clone(),
        })
    }
}

impl Db {
    pub fn pending_publication(&self) -> Result<Option<PublicationReview>> {
        let row: Option<(String, i64, String)> = self
            .conn
            .query_row(
                "SELECT id,expires,request FROM git_publication WHERE user_id=?1 AND approved IS NULL AND expires>?2",
                params![LOCAL_USER, now_ms()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(sql("read Git approval"))?;
        row.map(|(id, expires, json)| Ok(PublicationReview { id, expires, request: serde_json::from_str(&json).map_err(error)? })).transpose()
    }

    pub fn decide_publication(&self, review: &PublicationReview, approve: bool) -> Result<()> {
        self.try_write(|| {
            let changed = self
                .conn
                .execute(
                    "UPDATE git_publication SET approved=?1 WHERE user_id=?2 AND id=?3 AND request=?4 AND expires>?5 AND approved IS NULL",
                    params![approve, LOCAL_USER, review.id, serde_json::to_string(&review.request).map_err(error)?, now_ms()],
                )
                .map_err(sql("record Git approval"))?;
            if changed != 1 {
                return Err(error("This Git request expired or was already reviewed. Ask the agent to check Git status."));
            }
            Ok(())
        })?;
        self.signal_if_committed();
        Ok(())
    }

    /// Consume a matching decision before any network write, including a failed or ambiguous one.
    fn take_approval(&self, session: &str, request: &Publication) -> Result<()> {
        if session.is_empty() {
            return Err(error("Initialize an MCP session before requesting Git publication."));
        }
        let key = format!("{:x}", Sha256::digest(session));
        let json = serde_json::to_string(request).map_err(error)?;
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate).map_err(sql("begin Git approval"))?;
        let now = now_ms();
        let decision: Option<Option<bool>> = tx
            .query_row(
                "SELECT approved FROM git_publication WHERE user_id=?1 AND session_hash=?2 AND request=?3 AND expires>?4",
                params![LOCAL_USER, key, json, now],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql("check Git approval"))?;
        match decision {
            Some(Some(_)) => {
                tx.execute("DELETE FROM git_publication WHERE user_id=?1", [LOCAL_USER]).map_err(sql("consume Git approval"))?;
            }
            Some(None) => {}
            None => {
                let changed = tx
                    .execute(
                        "INSERT INTO git_publication (user_id,id,session_hash,request,expires) VALUES (?1,?2,?3,?4,?5)
                     ON CONFLICT(user_id) DO UPDATE SET id=excluded.id,session_hash=excluded.session_hash,request=excluded.request,
                     expires=excluded.expires,approved=NULL WHERE git_publication.expires<=?6 OR git_publication.approved=0
                     OR (git_publication.session_hash=excluded.session_hash AND git_publication.approved=1)",
                        params![LOCAL_USER, sheet_model::new_id("review"), key, json, now + 300_000, now],
                    )
                    .map_err(sql("request Git approval"))?;
                if changed != 1 {
                    return Err(error("Another Git publication is waiting for review in Sheet. Nothing was published."));
                }
            }
        }
        tx.commit().map_err(sql("finish Git approval"))?;
        self.shared.signal();
        match decision {
            Some(Some(true)) => Ok(()),
            Some(Some(false)) => Err(error("Git publication was declined. Nothing was published.")),
            _ => Err(error(
                "Approval required. Ask the user to review this request in Sheet or run sheet git approve in their terminal. After approval, repeat this exact call in the same session within five minutes. Nothing was published.",
            )),
        }
    }

    pub fn publish_branch(&self, session: &str, request: &Publication, expected_target: &str) -> Result<Option<(u64, String)>> {
        if request.target != expected_target {
            return Err(error("The Git destination changed. Check gitStatus again."));
        }
        self.take_approval(session, request)?;
        let draft = request.draft.as_deref();
        let link = self.repository(&request.design, draft)?.ok_or_else(|| error("The repository was disconnected. Check gitStatus."))?;
        if self.live_design_revision(&request.design, draft)?.is_none()
            || link.publication(&request.agent, &request.design, draft, &request.remote, &request.head, request.pr.clone())? != *request
        {
            return Err(error("The Git target or identity changed. Review the new destination before publishing."));
        }
        link.send(request)
    }
}
