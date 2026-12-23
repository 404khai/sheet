use super::*;
use crate::Db;
use projects::Scope;
use sheet_model::{
    Node, Operation, Transaction,
    frames::{FrameSpec, frame_node},
};
use std::fs;
use std::path::PathBuf;

pub(super) fn git(path: &Path, args: &[&str]) {
    let result = Command::new("git").current_dir(path).args(args).output().expect("start git");
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
}

pub(super) fn frame(name: &str) -> Node {
    frame_node(FrameSpec { parent: None, order: 1., name, width: 300., height: 100., left: 0., top: 0. })
}

pub(super) fn insert(db: &Db, id: &str, node: Node) {
    let revision = db.revision(id).expect("revision").expect("design");
    db.apply(id, revision, &Transaction::new("Insert", vec![Operation::NodeInsert { node }]), "test").expect("insert");
}

pub(super) fn commit(root: &Path, message: &str) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", message]);
}

/// A repository with one committed design that uses an image.
pub(super) fn fixture() -> (tempfile::TempDir, PathBuf, Db, String) {
    let tmp = tempfile::tempdir().expect("worktree");
    let root = tmp.path().canonicalize().expect("path");
    git(&root, &["init", "-q", "-b", "main"]);
    for (key, value) in [("user.name", "Sheet Test"), ("user.email", "sheet@example.test"), ("commit.gpgsign", "false"), ("core.hooksPath", ".git/no-hooks")] {
        git(&root, &["config", key, value]);
    }
    let db = Db::in_memory().expect("db");
    db.open_project(&root).expect("open");
    let id = db.create_in_project("Checkout", Some(&root)).expect("design").id;
    let asset = db.create_asset(Some(&id), "test.png", "image/png", b"asset").expect("asset");
    let mut node = frame("Checkout");
    if let Node::Element(n) = &mut node {
        n.styles.insert("background-image".into(), format!("url(asset:{asset})"));
    }
    insert(&db, &id, node);
    db.sync_projects(Scope::Everything).expect("write");
    commit(&root, "Add checkout");
    (tmp, root, db, id)
}

fn sides(root: &Path, base: &str, head: &str) -> Vec<(Option<String>, Option<String>)> {
    let mut out = Vec::new();
    revisions::compare(root, base, head, |before, after| {
        out.push((before.map(|s| s.document.name), after.map(|s| s.document.name)));
        Ok(())
    })
    .expect("compare");
    out
}

#[test]
fn compares_added_renamed_and_removed_designs_even_from_a_nested_directory() {
    let (_tmp, root, db, id) = fixture();
    let some = |name: &str| Some(name.to_owned());
    fs::write(root.join("designs/checkout/README.md"), "Notes").expect("note");
    db.rename(&id, "Payment").expect("rename");
    db.sync_projects(Scope::Everything).expect("write");
    commit(&root, "Rename");
    git(&root, &["rm", "-qr", "designs"]);
    git(&root, &["commit", "-qm", "Remove"]);
    let nested = root.join("code");
    fs::create_dir(&nested).expect("directory");
    assert_eq!(sides(&nested, "HEAD~2", "HEAD~1"), [(some("Checkout"), some("Payment"))]);
    assert_eq!(sides(&nested, "HEAD~1", "HEAD"), [(some("Payment"), None)]);
    assert!(sides(&nested, "HEAD", "HEAD").is_empty());
}

#[test]
fn compares_a_branch_with_the_commit_it_started_from() {
    let (_tmp, root, db, id) = fixture();
    git(&root, &["switch", "-qc", "feature"]);
    insert(&db, &id, frame("Help"));
    db.sync_projects(Scope::Everything).expect("write");
    commit(&root, "Help");
    git(&root, &["switch", "-q", "main"]);
    db.sync_projects(Scope::Everything).expect("read");
    insert(&db, &id, frame("Only on main"));
    db.sync_projects(Scope::Everything).expect("write");
    commit(&root, "Main moves on");
    let mut seen = 0;
    revisions::compare(&root, "main", "feature", |before, after| {
        assert_eq!(before.expect("start").document.nodes.len(), 1);
        assert_eq!(after.expect("feature").document.nodes.len(), 2);
        seen += 1;
        Ok(())
    })
    .expect("compare");
    assert_eq!(seen, 1);
}

#[cfg(unix)]
#[test]
fn committed_symlinks_are_never_read() {
    let (_tmp, root, _db, _id) = fixture();
    let styles = root.join("designs/checkout/styles.json");
    fs::remove_file(&styles).expect("remove");
    std::os::unix::fs::symlink("/etc/hosts", &styles).expect("link");
    commit(&root, "Link");
    assert!(revisions::compare(&root, "HEAD~1", "HEAD", |_, _| Ok(())).is_err());
}
