//! Only the local CLI and desktop can choose a checkout. Agent actions use
//! that connection and require the expected branch plus confirmation.
pub(crate) mod agent;
use sheet_db::{
    Db, DbError, b64,
    repository::{Snapshot, revisions},
};
use sheet_model::Document;
use sheet_render::{Images, capture::review};
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::Arc;

const HELP: &str = "sheet git open <repository-or-design-folder>
sheet git connect <designId> <repository> [draftId]
sheet git write <designId> <versionId> [draftId]
sheet git approve
sheet git diff <base> <head> <report.html>";

pub fn run(args: impl Iterator<Item = String>) -> i32 {
    let args: Vec<_> = args.collect();
    let parts: Vec<_> = args.iter().map(String::as_str).collect();
    match execute(&parts) {
        Ok(message) => {
            println!("{message}");
            0
        }
        Err(e) => {
            eprintln!("Sheet Git: {e}");
            1
        }
    }
}

fn execute(args: &[&str]) -> Result<String, DbError> {
    let db = || Db::open(&sheet_db::default_path());
    match args {
        ["diff", base, head, path] => report(Path::new("."), base, head, Path::new(path)),
        ["approve"] => approve(&db()?),
        ["open", dir] => {
            let target = db()?.open_repository(Path::new(dir))?;
            Ok(serde_json::json!({"designId":target.design, "draftId":target.draft}).to_string())
        }
        ["connect", design, dir, rest @ ..] if rest.len() <= 1 => {
            let link = db()?.connect_repository(design, rest.first().copied(), Path::new(dir))?;
            Ok(serde_json::json!({"worktree":link.tree.root,"branch":link.tree.branch}).to_string())
        }
        ["write", design, version, rest @ ..] if rest.len() <= 1 => {
            let db = db()?;
            let draft = rest.first().copied();
            let link = db.repository(design, draft)?.ok_or_else(|| DbError::Invalid("Connect this design or draft to a repository first.".into()))?;
            db.publish_version(design, draft, version, &link)?;
            Ok(serde_json::json!({"branch":link.tree.branch,"path":link.tree.root.join("design").join(design)}).to_string())
        }
        [] | ["--help"] | ["help"] => Ok(HELP.into()),
        _ => Err(DbError::Invalid(HELP.into())),
    }
}

fn approve(db: &Db) -> Result<String, DbError> {
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return Err(invalid("Review Git publication in Sheet or run this command in an interactive terminal."));
    }
    let review = db.pending_publication()?.ok_or_else(|| invalid("No Git publication is waiting for approval."))?;
    let request = &review.request;
    eprintln!("{} requests Git publication\n{}", request.agent, request.scope());
    eprintln!(
        "Checkout {:?}\nRemote {:?}  {:?}\nAccount {:?}\nBranch {:?}\nCommit {}",
        request.checkout,
        request.remote,
        request.destination,
        request.identity(),
        request.branch,
        request.head
    );
    if let Some(pr) = &request.pr {
        eprintln!("Draft into {:?}\nTitle {:?}\nBody {:?}", pr.base, pr.title, pr.body);
    }
    eprint!("Type yes to allow this once. Any other answer declines. ");
    std::io::stderr().flush().map_err(invalid)?;
    let mut reply = String::new();
    std::io::stdin().read_line(&mut reply).map_err(invalid)?;
    let approved = reply.trim() == "yes";
    db.decide_publication(&review, approved)?;
    Ok(if approved { "Approved once. Ask the agent to repeat the same request." } else { "Declined. Nothing was published." }.into())
}

fn html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn side(snapshot: Option<Snapshot>) -> (Arc<Document>, Images) {
    match snapshot {
        Some(s) => (Arc::new(s.document), Images::embedded(Arc::new(move |id| s.assets.get(id).map(|(_, bytes)| bytes.clone())))),
        None => (Arc::new(Document::empty("empty", "", 0.)), Images::embedded(Arc::new(|_| None))),
    }
}

fn invalid(e: impl std::fmt::Display) -> DbError {
    DbError::Invalid(e.to_string())
}

fn report(root: &Path, base: &str, head: &str, path: &Path) -> Result<String, DbError> {
    // Review is offline and never opens the library. Render only embedded or
    // versioned images, even when the branch came from an untrusted fork.
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new("."))).map_err(invalid)?;
    file.write_all(include_bytes!("git_report.html")).map_err(invalid)?;
    let mut count = 0;
    let mut designs = 0;
    let mut incomplete = false;
    revisions::compare(root, base, head, |before, after| {
        let name = match (&before, &after) {
            (Some(a), Some(b)) if a.document.name != b.document.name => format!("{} → {}", a.document.name, b.document.name),
            _ => after.as_ref().or(before.as_ref()).map_or_else(String::new, |s| s.document.name.clone()),
        };
        writeln!(file, "<h2>{}</h2>", html(&name)).map_err(invalid)?;
        let (a, left) = side(before);
        let (b, right) = side(after);
        let diff = a.diff(&b);
        writeln!(file, "<p>{} added · {} removed · {} edited</p>", diff.added, diff.removed, diff.changed).map_err(invalid)?;
        let result = review::compare(a, &left, b, &right).map_err(invalid)?;
        if result.incomplete {
            incomplete = true;
            writeln!(file, "<p>Some images could not be rendered offline. Check the assets in Sheet.</p>").map_err(invalid)?;
        }
        if result.changes.is_empty() {
            writeln!(file, "<p>No rendered frame differences detected.</p>").map_err(invalid)?;
        }
        designs += 1;
        count += result.changes.len();
        for change in result.changes {
            writeln!(file, "<section><h3>{} <small>{}</small></h3><div>", html(&change.description()), change.kind()).map_err(invalid)?;
            for (caption, frame) in [("Before", change.before), ("After", change.after)] {
                writeln!(file, "<figure><figcaption>{caption}</figcaption>").map_err(invalid)?;
                if let Some(frame) = frame {
                    writeln!(file, "<img alt='{caption}' src='data:image/png;base64,{}'>", b64::encode(&frame.png)).map_err(invalid)?;
                } else {
                    writeln!(file, "<p>Absent</p>").map_err(invalid)?;
                }
                writeln!(file, "</figure>").map_err(invalid)?;
            }
            writeln!(file, "</div></section>").map_err(invalid)?;
        }
        Ok(())
    })?;
    let summary = format!("Changed designs · {designs} / Affected frames · {count}{}", if incomplete { " / Some images unavailable offline" } else { "" });
    writeln!(file, "<footer>{summary}</footer></main>").map_err(invalid)?;
    file.persist_noclobber(path).map_err(|e| invalid(format!("Cannot save {} ({e}). Choose a new output path.", path.display())))?;
    Ok(summary)
}

#[cfg(test)]
mod tests {
    #[test]
    fn branch_labels_are_plain_text() {
        assert_eq!(super::html("<script>\"&"), "&lt;script&gt;&quot;&amp;");
    }
}
