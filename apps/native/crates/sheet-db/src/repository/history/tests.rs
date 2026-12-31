use super::super::tests::{as_version_1, commit, fixture, frame, git, insert, replace_image};
use super::*;
use crate::Listing;
use crate::repository::projects::Scope;

fn sync(db: &Db) {
    db.sync_projects(Scope::Everything).expect("sync");
}

fn log(root: &Path, folder: &str) -> History {
    let header = std::fs::read(root.join(FOLDER).join(folder).join("document.json")).expect("header");
    let header: serde_json::Value = serde_json::from_slice(&header).expect("JSON");
    read(root, folder, header["id"].as_str().unwrap_or_default()).expect("read").expect("repository")
}

fn subjects(history: &History) -> Vec<&str> {
    history.commits.iter().map(|c| c.subject.as_str()).collect()
}

#[test]
fn lists_the_commits_of_one_design_and_whether_its_files_are_committed() {
    let (_tmp, root, db, id) = fixture();
    std::fs::write(root.join("app.js"), "code").expect("code");
    commit(&root, "Only code");
    let history = log(&root, "checkout");
    assert_eq!(subjects(&history), ["Add checkout"]);
    assert_eq!((history.branch.as_deref(), history.changes), (Some("main"), Changes::None));
    assert_eq!(history.commits[0].author, "Sheet Test");
    insert(&db, &id, frame("Help"));
    sync(&db);
    assert_eq!(log(&root, "checkout").changes, Changes::Uncommitted);
    commit(&root, "Add help");
    git(&root, &["switch", "-q", "--detach"]);
    let history = log(&root, "checkout");
    assert_eq!(subjects(&history), ["Add help", "Add checkout"]);
    assert_eq!((history.branch, history.changes), (None, Changes::None));
}

#[test]
fn a_renamed_design_keeps_its_history() {
    let (_tmp, root, db, id) = fixture();
    let first = log(&root, "checkout").commits[0].hash.clone();
    db.rename(&id, "Payment").expect("rename");
    sync(&db);
    commit(&root, "Rename");
    assert_eq!(subjects(&log(&root, "payment")), ["Rename", "Add checkout"]);
    let old = at(&root, "payment", &id, &first).expect("read").expect("design");
    assert_eq!(old.document.name, "Checkout");
    assert_eq!(old.assets.len(), 1);
}

#[test]
fn history_checks_the_design_at_each_changed_path_even_after_reuse() {
    let (_tmp, root, db, id) = fixture();
    db.rename(&id, "Payment").expect("rename");
    sync(&db);
    commit(&root, "Move checkout");
    let old = root.join("designs/checkout");
    std::fs::create_dir(&old).expect("reuse");
    std::fs::write(old.join("document.json"), r#"{"id":"design_other"}"#).expect("other");
    commit(&root, "Another design");
    std::fs::write(old.join("note.txt"), "secret").expect("unrelated file");
    commit(&root, "Private note");
    std::fs::write(root.join("designs/payment/note.txt"), "shared").expect("file");
    commit(&root, "Shared file only");
    assert_eq!(subjects(&log(&root, "payment")), ["Shared file only", "Move checkout", "Add checkout"]);
    assert_eq!(subjects(&log(&root, "checkout")), ["Private note", "Another design"]);
    std::fs::write(old.join("document.json"), r#"{"id":"design_new"}"#).expect("replacement");
    assert!(log(&root, "checkout").commits.is_empty());
    commit(&root, "Replace the occupant");
    assert_eq!(subjects(&log(&root, "checkout")), ["Replace the occupant"]);
}

#[test]
fn folders_without_git_commits_or_tracked_files_are_not_errors() {
    let tmp = tempfile::tempdir().expect("folder");
    std::fs::create_dir_all(tmp.path().join("designs/home")).expect("folder");
    std::fs::write(tmp.path().join("designs/home/document.json"), "{}").expect("file");
    assert_eq!(read(tmp.path(), "home", "").expect("read"), None);
    git(tmp.path(), &["init", "-q", "-b", "main"]);
    let history = log(tmp.path(), "home");
    assert!(history.commits.is_empty());
    assert_eq!(history.changes, Changes::Uncommitted);
    std::fs::write(tmp.path().join(".gitignore"), "designs/\n").expect("ignore");
    assert_eq!(log(tmp.path(), "home").changes, Changes::Ignored);
}

#[test]
fn restoring_a_commit_is_an_uncommitted_change_and_keeps_uncommitted_edits() {
    let (_tmp, root, db, id) = fixture();
    let first = log(&root, "checkout").commits[0].hash.clone();
    insert(&db, &id, frame("Committed"));
    sync(&db);
    commit(&root, "Second");
    let revision = || db.revision(&id).expect("revision").expect("design");

    let restored = db.restore_commit(&id, &first, revision(), Some("main")).expect("restore");
    assert_eq!((restored.document.nodes.len(), restored.kept), (1, None));
    sync(&db);
    let history = log(&root, "checkout");
    assert_eq!((history.commits.len(), history.changes), (2, Changes::Uncommitted));

    insert(&db, &id, frame("Never committed"));
    assert!(db.restore_commit(&id, &first, revision() - 1, Some("main")).is_err(), "a stale revision is refused");
    assert!(matches!(db.restore_commit(&id, &first, revision(), Some("other")), Err(crate::DbError::Conflict { .. })), "a stale branch is refused");
    let second = history.commits[0].hash.clone();
    let restored = db.restore_commit(&id, &second, revision(), Some("main")).expect("restore");
    let kept = restored.kept.expect("copy");
    let copy = db.list(Listing::Active).expect("designs").into_iter().find(|d| d.name == kept).expect("in the library");
    assert!(db.get(&copy.id).expect("copy").document.to_json().contains("Never committed"));
    assert!(db.design_files(&copy.id).expect("files").is_none(), "the copy stays out of the project");
    sync(&db);
    assert_eq!(log(&root, "checkout").changes, Changes::None);
}

#[test]
fn a_design_does_not_inherit_the_history_of_one_it_resembles() {
    let (_tmp, root, db, _) = fixture();
    let twin = db.create_in_project("Checkous", Some(&root)).expect("design").id;
    insert(&db, &twin, frame("Checkout"));
    sync(&db);
    commit(&root, "Add twin");
    let blank = db.create_in_project("Blank", Some(&root)).expect("design").id;
    insert(&db, &blank, frame("Checkout"));
    sync(&db);
    commit(&root, "Add blank");
    db.rename(&blank, "Plain").expect("rename");
    sync(&db);
    commit(&root, "Rename blank");
    assert_eq!(subjects(&log(&root, "checkous")), ["Add twin"]);
    assert_eq!(subjects(&log(&root, "plain")), ["Rename blank", "Add blank"]);
}

#[test]
fn restoring_brings_back_replaced_images_and_leaves_other_designs_theirs() {
    let (_tmp, root, db, id) = fixture();
    let first = log(&root, "checkout").commits[0].hash.clone();
    let image = |id: &str| {
        let doc = db.get(id).expect("design").document;
        let asset = sheet_model::assets::references(&doc).into_iter().next().expect("image").into_owned();
        db.asset_bytes(&asset).expect("read").expect("asset").1
    };
    let dir = root.join("designs/checkout");
    let asset = sheet_model::assets::references(&db.get(&id).expect("design").document).into_iter().next().expect("image").into_owned();
    let twin = db.duplicate(&id).expect("duplicate").id;
    sync(&db);

    replace_image(&dir, &asset, b"replaced");
    sync(&db);
    assert_eq!((image(&id), image(&twin)), (b"replaced".to_vec(), b"asset".to_vec()), "the duplicate keeps its picture");
    commit(&root, "Replace the image");

    replace_image(&dir, &asset, b"uncommitted");
    sync(&db);
    let revision = db.revision(&id).expect("revision").expect("design");
    let restored = db.restore_commit(&id, &first, revision, Some("main")).expect("restore");
    let kept = restored.kept.expect("the uncommitted picture is kept");
    sync(&db);
    let copy = db.list(Listing::Active).expect("designs").into_iter().find(|d| d.name == kept).expect("copy").id;
    assert_eq!((image(&id), image(&copy), image(&twin)), (b"asset".to_vec(), b"uncommitted".to_vec(), b"asset".to_vec()));
    let file = std::fs::read_dir(dir.join("assets")).expect("assets").next().expect("image").expect("entry").path();
    assert_eq!(std::fs::read(&file).expect("file"), b"asset", "the restored picture reaches the project");
    assert_eq!(log(&root, "checkout").changes, Changes::Uncommitted);
}

#[test]
fn restoring_a_pointer_from_git_lfs_into_version_2_is_refused() {
    let (_tmp, root, db, id) = fixture();
    let dir = root.join("designs/checkout");
    let asset = sheet_model::assets::references(&db.get(&id).expect("design").document).into_iter().next().expect("image").into_owned();
    as_version_1(&dir);
    replace_image(&dir, &asset, b"version https://git-lfs.github.com/spec/v1\n");
    commit(&root, "Version 1 in Git LFS");
    let old = log(&root, "checkout").commits[0].hash.clone();
    replace_image(&dir, &asset, b"asset");
    sync(&db);
    db.upgrade_project(&root).expect("upgrade");
    commit(&root, "Upgrade");
    let revision = db.revision(&id).expect("revision").expect("design");
    assert!(db.restore_commit(&id, &old, revision, Some("main")).expect_err("a pointer").to_string().contains("Git LFS"));
    assert_eq!((db.revision(&id).expect("revision"), db.asset_bytes(&asset).expect("read").expect("asset").1), (Some(revision), b"asset".to_vec()));
}
