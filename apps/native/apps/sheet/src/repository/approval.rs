use super::{App, status};
use crate::theme::{Theme, ty};
use crate::widgets::{label, modal, primary, secondary};
use rune::{El, ScrollSpec, col, row};
use sheet_db::repository::PublicationReview;

pub fn decline(app: &mut App) {
    decide(app, false);
}

fn decide(app: &mut App, allow: bool) {
    let Some(review) = app.git_review.take() else { return };
    let Ok(db) = &app.db else { return };
    match db.decide_publication(&review, allow) {
        Err(e) if e.is_busy() => {
            app.git_review = Some(review);
            status(app, "The library is busy. Your decision wasn’t saved. Try again.".into());
        }
        Err(e) => status(app, e.to_string()),
        Ok(()) if allow => status(app, "Approved once. The agent can now repeat this request.".into()),
        Ok(()) => {}
    }
}

pub fn view(t: &Theme, review: &PublicationReview) -> El {
    let request = &review.request;
    let heading = if request.pr.is_some() { "Allow a draft pull request?" } else { "Allow a Git push?" };
    let field = |title: &'static str, value: &str| {
        row().w_full().gap(8.).child(label(title, ty::SM, t.muted_fg).w(82.)).child(label(value.to_owned(), ty::SM, t.ink).wrap().min_w(0.).grow(1.))
    };
    let mut details = col()
        .w_full()
        .gap(8.)
        .child(field("Agent", &request.agent))
        .child(field("Account", &request.identity()))
        .child(field("Checkout", &request.checkout))
        .child(field("Destination", &request.destination))
        .child(field("Branch", &request.branch))
        .child(field("Commit", &request.head));
    if let Some(pr) = &request.pr {
        details = details.child(field("Into", &pr.base)).child(field("Title", &pr.title));
        if !pr.body.is_empty() {
            details = details.child(field("Body", &pr.body));
        }
    }
    let id = review.id.clone();
    let buttons = row().w_full().justify_end().gap(8.).child(secondary(t, "git/decline", "Decline").on_press(decline)).child(
        primary(t, "git/allow", "Allow once").on_press(move |app: &mut App| {
            if app.git_review.as_ref().is_some_and(|current| current.id == id) {
                decide(app, true);
            }
        }),
    );
    let panel = col()
        .w(464.)
        .padding(18.)
        .gap(14.)
        .role("dialog")
        .label(heading)
        .modal(true, decline)
        .child(label(heading, ty::TITLE, t.ink))
        .child(label(request.scope(), ty::SM, t.muted_fg).w_full().wrap())
        .child(col().key("git/review/details").max_h(250.).w_full().scroll(ScrollSpec::default()).child(details))
        .child(buttons);
    modal(t, "git/review", panel, decline)
}

#[test]
fn desktop_review_authorizes_the_displayed_request_once() {
    let dir = tempfile::tempdir().expect("library");
    let path = dir.path().join("git.db");
    let mut app = App::init_at(path.clone(), true);
    app.create();
    let id = app.editor().expect("editor").design.id.clone();
    let agent = sheet_db::Db::open_worker(&path).expect("agent");
    let git = |args: &[&str]| {
        let result = std::process::Command::new("git").current_dir(dir.path()).args(args).output().expect("git");
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        String::from_utf8(result.stdout).expect("output").trim().to_owned()
    };
    git(&["init", "-q", "-b", "billing"]);
    git(&["init", "-q", "--bare", "private.git"]);
    git(&["remote", "add", "origin", "./private.git"]);
    for (key, value) in [("user.name", "Sheet"), ("user.email", "sheet@example.test"), ("commit.gpgsign", "false"), ("core.hooksPath", ".git/no-hooks")] {
        git(&["config", key, value]);
    }
    let link = agent.connect_repository(&id, None, dir.path()).expect("connect");
    let version = agent.save_version(&id, "First", &agent.get(&id).expect("read").document).expect("save");
    let link = agent.publish_version(&id, None, &version, &link).expect("write");
    let head = agent.commit_repository(&id, None, &link).expect("commit");
    let request = link.publication("Agent", &id, None, "origin", &head, None).expect("prepare");
    let target = link.target_id().expect("target");
    let publish = || agent.publish_branch("session", &request, &target);
    assert!(publish().is_err());
    crate::poll(&mut app, 1., &mut rune::Tx { clock: 1., ..Default::default() });
    let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
    rt.frame(0.);
    assert!(rt.find("git/allow").is_some());
    assert!(rt.find("git/decline").is_some());
    let mut writer = rusqlite::Connection::open(&path).expect("second writer");
    let lock = writer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).expect("hold library");
    for button in ["git/allow", "git/decline"] {
        rt.click(button);
        assert!(rt.state.git_review.is_some(), "a busy library must allow retrying {button}");
        assert_eq!(agent.pending_publication().expect("pending"), rt.state.git_review);
    }
    drop(lock);
    rt.click("git/allow");
    rt.frame(0.016);
    assert!(rt.state.git_review.is_none());
    assert_eq!(git(&["--git-dir=private.git", "branch", "--list"]), "");
    publish().expect("approved");
    assert_eq!(git(&["--git-dir=private.git", "rev-parse", "refs/heads/billing"]), head);
    assert!(publish().is_err());
}
