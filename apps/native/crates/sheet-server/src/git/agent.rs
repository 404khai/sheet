use crate::tools::{Out, ToolError, str_arg};
use serde_json::{Value, json};
use sheet_db::{
    Db,
    repository::{PullRequest, Status},
};

pub(crate) fn execute(db: &Db, agent: &crate::Agent, tool: &str, args: &Value) -> Out {
    let id = str_arg(args, "designId")?;
    let draft = args.get("draftId").map(|_| str_arg(args, "draftId")).transpose()?;
    let result = run(db, agent, tool, args, id, draft);
    if (result.is_err() || matches!(tool, "writeGitVersion" | "commitGitVersion" | "openGitChanges"))
        && let Err(error) = db.notify_git(id, draft, result.as_ref().err().map(|e| e.0.as_str()))
    {
        eprintln!("Could not notify the editor of the Git action ({error}).");
    }
    result
}

fn run(db: &Db, agent: &crate::Agent, tool: &str, args: &Value, id: &str, draft: Option<&str>) -> Out {
    if let Some(schema) = crate::TOOLS.as_array().and_then(|tools| tools.iter().find(|t| t["name"] == tool))
        && args.as_object().is_some_and(|map| map.keys().any(|key| schema["inputSchema"]["properties"].get(key).is_none()))
    {
        return Err("Unsupported Git option. Check the tool's arguments and try again.".into());
    }
    if db.live_design_revision(id, draft)?.is_none() {
        return Err("Choose a live design or draft.".into());
    }
    let Some(link) = db.repository(id, draft)? else {
        if tool == "gitStatus" {
            return Ok(json!({"connected": false}));
        }
        return Err("Connect this design or draft in History or with sheet git connect first.".into());
    };
    let branch = &link.tree.branch;
    if tool == "gitStatus" {
        let (status, remotes) = link.inspect(id)?;
        let (state, current) = match &status {
            Status::Switched(current) => ("switched", current),
            Status::Incoming => ("incoming", branch),
            Status::Missing => ("missing", branch),
            Status::Local => ("local", branch),
            Status::Written => ("written", branch),
            Status::ReviewIndex => ("reviewIndex", branch),
            Status::Committed => ("committed", branch),
        };
        return Ok(json!({
            "connected": true, "branch": branch, "checkedOutBranch": current, "state": state,
            "versionId": link.version, "head": link.tree.head()?, "remotes": remotes, "targetId": link.target_id()?,
        }));
    }
    if args["confirmed"] != true {
        return Err(ToolError(format!("{tool} requires confirmed: true after user authorization.")));
    }
    if agent.session.is_empty() {
        return Err("Initialize an MCP session before making Git changes.".into());
    }
    let target = str_arg(args, "expectedTarget")?;
    if target != link.target_id()? {
        return Err("The checkout or remote changed. Check gitStatus again before continuing.".into());
    }
    let expected = str_arg(args, "expectedBranch")?;
    if tool == "openGitChanges" {
        let tree = sheet_db::repository::Worktree { root: link.tree.root, branch: expected.into() };
        let opened = db.open_checkout(tree, id)?;
        return Ok(json!({"designId": opened.design, "draftId": opened.draft}));
    }
    if branch != expected {
        return Err("The Git connection changed. Check gitStatus again.".into());
    }
    match tool {
        "writeGitVersion" => {
            let version = str_arg(args, "versionId")?;
            db.publish_version(id, draft, version, &link)?;
            Ok(json!({"branch": branch, "versionId": version, "path": format!("design/{id}")}))
        }
        "commitGitVersion" => {
            if link.version.as_deref() != Some(str_arg(args, "versionId")?) {
                return Err("The checkout does not contain that saved version. Check gitStatus and writeGitVersion first.".into());
            }
            let head = db.commit_repository(id, draft, &link)?;
            Ok(json!({"branch": branch, "head": head, "versionId": link.version}))
        }
        "pushGitBranch" => {
            let remote = str_arg(args, "remote")?;
            let head = str_arg(args, "expectedHead")?;
            let request = link.publication(&agent.name, id, draft, remote, head, None)?;
            db.publish_branch(&agent.session, &request, target)?;
            Ok(json!({"branch": branch, "head": head, "remote": remote}))
        }
        "createGitPullRequest" => {
            let base = str_arg(args, "base")?;
            let title = str_arg(args, "title")?.trim();
            let body = match args.get("body") {
                Some(Value::String(body)) => body.as_str(),
                None => "",
                _ => return Err("Pass body as plain text.".into()),
            };
            if base == branch || base.trim().is_empty() || title.is_empty() || title.chars().count() > 256 || body.chars().count() > 65536 {
                return Err("Choose a different base branch, a title of 1–256 characters and a body of up to 65536 characters.".into());
            }
            let head = str_arg(args, "expectedHead")?;
            let pr = PullRequest { base: base.into(), title: title.into(), body: body.into() };
            let request = link.publication(&agent.name, id, draft, str_arg(args, "remote")?, head, Some(pr))?;
            let (number, url) =
                db.publish_branch(&agent.session, &request, target)?.ok_or_else(|| ToolError("Could not verify the draft PR. Check GitHub.".into()))?;
            Ok(json!({"number":number, "url":url, "draft":true, "head":head}))
        }
        _ => Err("Unknown Git operation.".into()),
    }
}
