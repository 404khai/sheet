use super::*;
use sheet_model::{
    Operation, Transaction,
    frames::{FrameSpec, frame_node},
};
use std::collections::BTreeMap;

#[test]
fn repository_snapshots_round_trip_more_than_twenty_five_thousand_nodes() {
    let tmp = tempfile::tempdir().expect("snapshot directory");
    let db = Db::in_memory().expect("db");
    let id = db.create("Large library").expect("design").id;
    let mut doc = db.get(&id).expect("document").document;
    let root = frame_node(FrameSpec { parent: None, order: 1., name: "Library", width: 300., height: 100., left: 0., top: 0. });
    let root_id = root.id().to_owned();
    doc.roots.push(root_id.clone());
    doc.nodes.insert(root_id.clone(), root);
    for index in 0..25_000 {
        let node = sheet_model::Node::Text(sheet_model::TextNode {
            id: format!("text-{index}"), parent_id: Some(root_id.clone()), order: index as f64, text: "x".into(),
        });
        doc.nodes.insert(node.id().into(), node);
    }
    let version = db.save_version(&id, "Large", &doc).expect("save large version");
    let saved = db.version_document(&version).expect("reopen large version");
    assert_eq!(saved, doc);
    let dir = tmp.path().join(&id);
    Snapshot::collect(&db, saved).expect("collect").write(&dir).expect("write snapshot");
    let (snapshot, _) = Snapshot::read(&dir).expect("read large snapshot");
    // Repository checkpoints omit the editor's local save clocks.
    doc.metadata.created_at = 0.;
    doc.metadata.updated_at = 0.;
    assert!(snapshot.document == doc, "large snapshot preserves all authored content");
}

fn git(path: &Path, args: &[&str]) {
    let result = Command::new("git").current_dir(path).args(args).output().expect("start git");
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
}

pub(super) fn fixture() -> (tempfile::TempDir, Db, String, String) {
    let tmp = tempfile::tempdir().expect("worktree");
    git(tmp.path(), &["init", "-q", "-b", "main"]);
    for (key, value) in [("user.name", "Sheet Test"), ("user.email", "sheet@example.test"), ("commit.gpgsign", "false"), ("core.hooksPath", ".git/no-hooks")] {
        git(tmp.path(), &["config", key, value]);
    }
    let db = Db::in_memory().expect("db");
    let id = db.create("Checkout").expect("design").id;
    let asset = db.create_asset(Some(&id), "test.png", "image/png", b"asset").expect("asset");
    let mut node = frame_node(FrameSpec { parent: None, order: 1., name: "Checkout", width: 300., height: 100., left: 0., top: 0. });
    if let sheet_model::Node::Element(n) = &mut node {
        n.styles.insert("background-image".into(), format!("url(asset:{asset})"));
    }
    db.apply(&id, 0, &Transaction::new("Insert", vec![Operation::NodeInsert { node }]), "test").expect("insert");
    let doc = db.get(&id).expect("read").document;
    let version = db.save_version(&id, "Original", &doc).expect("commit");
    let link = db.connect_repository(&id, None, tmp.path()).expect("connect");
    db.publish_version(&id, None, &version, &link).expect("write");
    (tmp, db, id, version)
}

#[test]
fn approval_expires_and_does_not_follow_an_identical_relinked_checkout() {
    let (tmp, db, id, _) = fixture();
    let root = tmp.path();
    git(root, &["init", "-q", "--bare", "dest.git"]);
    let dest = root.join("dest.git");
    let url = dest.to_str().expect("path");
    git(root, &["remote", "add", "origin", url]);
    let link = db.repository(&id, None).expect("link").expect("connected");
    let head = db.commit_repository(&id, None, &link).expect("commit");
    let target = link.target_id().expect("target");
    let request = link.publication("Agent", &id, None, "origin", &head, None).expect("push");
    let publish = || db.publish_branch("session", &request, &target);
    let review = || db.pending_publication().expect("read approval").expect("pending");
    assert!(publish().is_err());
    let first = review();
    db.decide_publication(&first, true).expect("approve");
    db.conn.execute("UPDATE git_publication SET expires=0", []).expect("expire");
    assert!(publish().is_err());
    let fresh = review();
    assert_ne!(fresh.id, first.id);
    db.decide_publication(&fresh, true).expect("approve again");
    git(root, &["clone", "-q", "--local", ".", "other"]);
    let second = root.join("other");
    git(&second, &["remote", "set-url", "origin", url]);
    let other = db.connect_repository(&id, None, &second).expect("relink");
    assert_eq!(other.tree.head().expect("head").as_ref(), Some(&head));
    assert_ne!(other.target_id().expect("new target"), target);
    assert!(publish().expect_err("wrong checkout").to_string().contains("target or identity changed"));
    assert!(text(&dest, &["branch", "--list"]).expect("empty").is_empty());
}

#[test]
fn push_uses_the_reviewed_destination_even_with_chained_rewrites() {
    let (tmp, db, id, _) = fixture();
    let root = tmp.path();
    let link = db.repository(&id, None).expect("link").expect("connected");
    let head = db.commit_repository(&id, None, &link).expect("commit");
    for name in ["reviewed.git", "other.git"] {
        git(root, &["init", "-q", "--bare", name]);
    }
    let reviewed = root.join("reviewed.git").canonicalize().expect("destination");
    let other = root.join("other.git").canonicalize().expect("other");
    git(root, &["remote", "add", "origin", "alias:project"]);
    git(root, &["config", &format!("url.{}.insteadOf", reviewed.display()), "alias:project"]);
    git(root, &["config", &format!("url.{}.insteadOf", other.display()), reviewed.to_str().expect("path")]);
    let request = link.publication("Agent", &id, None, "origin", &head, None).expect("push");
    assert_eq!(Path::new(&request.destination), reviewed);
    link.send(&request).expect("push to the approved destination");
    assert_eq!(text(&reviewed, &["rev-parse", "refs/heads/main"]).expect("published"), head);
    assert!(text(&other, &["branch", "--list"]).expect("unapproved").is_empty());
}

#[test]
fn executable_checkpoint_blobs_are_regular_files_but_symlinks_are_not() {
    let (tmp, db, id, _) = fixture();
    let root = tmp.path();
    let original = db.repository(&id, None).expect("link").expect("connected");
    db.commit_repository(&id, None, &original).expect("initial");
    let path = format!("design/{id}/document.json");
    git(root, &["config", "core.filemode", "false"]);
    git(root, &["update-index", "--chmod=+x", "--", &path]);
    git(root, &["commit", "-qm", "Tracked as executable"]);
    let mut doc = db.get(&id).expect("main").document;
    doc.metadata.page_one_name = Some("Next".into());
    let version = db.save_version(&id, "Next", &doc).expect("save");
    let next = db.publish_version(&id, None, &version, &original).expect("write");
    db.commit_repository(&id, None, &next).expect("commit regular executable file");
    assert!(text(root, &["ls-tree", "HEAD", "--", &path]).expect("mode").starts_with("100755 blob "));
    let oid = text(root, &["rev-parse", &format!("HEAD:{path}")]).expect("blob");
    git(root, &["update-index", "--cacheinfo", "120000", &oid, &path]);
    let tree = text(root, &["write-tree"]).expect("tree");
    assert!(revisions::fingerprint(root, &tree, &id).is_err());
}

#[test]
fn reopening_recovers_interrupted_writes_on_both_sides_of_the_sqlite_commit() {
    for step in ["backup", "installed", "committed", "external edit", "foreign lock", "first write"] {
        let (tmp, _source, id, _) = fixture();
        let root = tmp.path();
        let library = root.join("library.db");
        let db = Db::open(&library).expect("library");
        db.open_repository(root).expect("import");
        let dir = root.join("design").join(&id);
        if step == "first write" {
            fs::remove_dir_all(&dir).expect("remove checkout copy");
            db.connect_repository(&id, None, root).expect("empty checkout");
        }
        let before = db.repository(&id, None).expect("link").expect("connected");
        let mut doc = db.get(&id).expect("main").document;
        doc.metadata.page_one_name = Some("New page name".into());
        let version = db.save_version(&id, "New page", &doc).expect("version");
        let stage = tempfile::Builder::new().prefix(".sheet-write-").tempdir_in(root.join("design")).expect("stage");
        let next = stage.path().join(&id);
        Snapshot::collect(&db, doc).expect("collect").write(&next).expect("stage");
        let digest = snapshot::fingerprint(&next).expect("digest");
        let write = checkpoint::Write::begin(&db.conn, stage, &id, &before, &digest).expect("journal");
        write.lock().expect("locks");
        let stage = write.stage();
        let index = root.join(".git/index.lock");
        let head = root.join(".git/HEAD.lock");
        Db::open(&library).expect("opening another window leaves a live writer alone");
        assert!(index.exists() && head.exists() && next.exists());

        let after = Link { tree: before.tree.clone(), version: Some(version.clone()), fingerprint: Some(digest) };
        let tx = db.conn.unchecked_transaction().expect("start");
        db.link(&id, None, &after).expect("update");
        write.mark_committed(&tx).expect("record");
        if before.fingerprint.is_some() {
            fs::rename(&dir, stage.join("previous")).expect("backup");
        }
        if step != "backup" {
            fs::rename(&next, &dir).expect("install");
        }
        if step == "committed" {
            tx.commit().expect("commit");
        } else {
            drop(tx);
        }
        // Model process termination: OS releases the writer, Git lock files
        // and the stage remain, SQLite retains only committed changes.
        drop(write);
        drop(db);
        let document = dir.join("document.json");
        let written = fs::read(&document).ok();
        if step == "external edit" {
            fs::write(dir.join("document.json"), "other work").expect("concurrent edit");
        }
        if step == "foreign lock" {
            fs::write(&index, "owned by Git").expect("another writer");
        }
        let db = Db::open(&library).expect("reopen");
        if step == "external edit" || step == "foreign lock" {
            assert_eq!(current(&stage.join("previous")).expect("backup"), before.fingerprint);
            if step == "external edit" {
                assert_eq!(fs::read(&document).expect("preserved"), b"other work");
                assert!(index.exists(), "failed recovery must keep the index lock");
                fs::write(&document, written.expect("installed document")).expect("resolve conflicting edit");
            } else {
                assert_eq!(fs::read(&index).expect("foreign lock"), b"owned by Git");
                fs::remove_file(&index).expect("foreign writer finished");
            }
            assert!(head.exists(), "retain our lock until recovery succeeds");
            checkpoint::recover_checkout(&db.conn, &before.tree).expect("retry after resolving conflict");
        }
        let expected = if step == "committed" { &after } else { &before };
        assert_eq!(current(&dir).expect("files"), expected.fingerprint, "{step}");
        assert_eq!(db.repository(&id, None).expect("link").as_ref(), Some(expected));
        assert!(!stage.exists() && !index.exists() && !head.exists(), "{step}");
        db.publish_version(&id, None, &version, expected).expect("retry");
    }
}

#[test]
fn cleanup_can_restart_after_each_removal_without_repeating_a_rollback() {
    let (tmp, db, id, _) = fixture();
    let root = tmp.path();
    let link = db.repository(&id, None).expect("link").expect("connected");
    let index = root.join(".git/index.lock");
    let head = root.join(".git/HEAD.lock");
    let dir = link.tree.directory(&id).expect("dir");
    for step in 0..=6 {
        let stage = tempfile::Builder::new().prefix(".sheet-write-").tempdir_in(root.join("design")).expect("stage");
        let write = checkpoint::Write::begin(&db.conn, stage, &id, &link, "discarded").expect("journal");
        write.lock().expect("locks");
        let stage = write.stage();
        let discard = stage.join(&id);
        fs::create_dir(&discard).expect("discard");
        fs::write(discard.join("partial"), "leftover").expect("partial");
        db.conn.execute("UPDATE git_checkpoint_write SET cleanup=1", []).expect("cleanup");
        drop(write);
        if step >= 1 {
            fs::remove_file(&index).expect("release index");
        }
        if step >= 2 {
            fs::remove_file(&head).expect("release HEAD");
        }
        if step >= 3 {
            fs::remove_file(discard.join("partial")).expect("partially removed");
        }
        if step >= 4 {
            fs::remove_dir(discard).expect("removed");
        }
        if step >= 5 {
            fs::remove_file(stage.join("owner")).expect("release marker");
        }
        if step >= 6 {
            fs::remove_dir(&stage).expect("retire");
        }
        if step == 1 {
            fs::write(&index, "new owner").expect("another Git process");
        }
        for _ in 0..2 {
            checkpoint::recover_checkout(&db.conn, &link.tree).expect("restart cleanup");
        }
        if step == 1 {
            assert_eq!(fs::read(&index).expect("foreign lock"), b"new owner");
            fs::remove_file(&index).expect("finished");
        }
        assert!(!stage.exists() && !index.exists() && !head.exists(), "step {step}");
        assert_eq!(db.conn.query_row("SELECT count(*) FROM git_checkpoint_write", [], |r| r.get::<_, i64>(0)).expect("journal"), 0);
        assert_eq!(current(&dir).expect("checkout"), link.fingerprint);
    }
}

#[test]
fn missing_marker_cannot_discard_an_active_backup_or_strand_an_empty_legacy_stage() {
    let (tmp, db, id, version) = fixture();
    let link = db.repository(&id, None).expect("link").expect("connected");
    let stage = tempfile::Builder::new().prefix(".sheet-write-").tempdir_in(tmp.path().join("design")).expect("stage");
    let write = checkpoint::Write::begin(&db.conn, stage, &id, &link, "new").expect("journal");
    let stage = write.stage();
    drop(write);
    let dir = link.tree.directory(&id).expect("dir");
    let backup = stage.join("previous");
    fs::rename(&dir, &backup).expect("backup");
    fs::remove_file(stage.join("owner")).expect("missing marker");
    assert!(checkpoint::recover_checkout(&db.conn, &link.tree).is_err());
    assert_eq!(current(&backup).expect("preserved"), link.fingerprint);
    fs::rename(&backup, &dir).expect("previously restored");
    checkpoint::recover_checkout(&db.conn, &link.tree).expect("legacy cleanup");
    assert!(!stage.exists());
    db.publish_version(&id, None, &version, &link).expect("can publish again");
}

#[test]
fn failed_tracking_commit_restores_the_checkout_and_allows_retry() {
    let (tmp, db, id, _) = fixture();
    let link = db.repository(&id, None).expect("link").expect("connected");
    let path = tmp.path().join("design").join(&id);
    let mut doc = db.get(&id).expect("main").document;
    doc.metadata.page_one_name = Some("Next".into());
    let version = db.save_version(&id, "Next", &doc).expect("save");
    db.conn
        .execute_batch(
            "
        CREATE TABLE fail_commit (k TEXT REFERENCES user(id) DEFERRABLE INITIALLY DEFERRED);
        CREATE TRIGGER fail_tracking AFTER INSERT ON design_repository BEGIN
            INSERT INTO fail_commit VALUES ('missing');
        END;
    ",
        )
        .expect("defer failure until commit");
    let err = db.publish_version(&id, None, &version, &link).expect_err("commit fails");
    assert_eq!(current(&path).expect("checkout"), link.fingerprint, "{err}");
    assert_eq!(db.repository(&id, None).expect("tracking").as_ref(), Some(&link));
    db.conn.execute_batch("DROP TRIGGER fail_tracking").expect("recover");
    db.publish_version(&id, None, &version, &link).expect("retry");
}

#[cfg(unix)]
#[test]
fn commit_refuses_staged_bytes_different_from_the_written_version() {
    let (tmp, db, id, _) = fixture();
    let root = tmp.path();
    let link = db.repository(&id, None).expect("link").expect("connected");
    fs::write(root.join(".gitattributes"), "design/**/document.json filter=change\n").expect("filter");
    git(root, &["config", "filter.change.clean", "cat; echo changed"]);
    assert!(db.commit_repository(&id, None, &link).is_err());
    assert!(link.tree.head().expect("head").is_none());
    assert!(text(root, &["diff", "--cached", "--name-only"]).expect("index").is_empty());
}

#[test]
fn unfinished_git_operations_block_writes_and_leave_the_checkpoint_intact() {
    let (tmp, db, id, version) = fixture();
    let link = db.repository(&id, None).expect("link").expect("connected");
    let root = tmp.path();
    for marker in ["MERGE_HEAD", "CHERRY_PICK_HEAD", "rebase-merge", "REVERT_HEAD"] {
        let path = root.join(".git").join(marker);
        fs::write(&path, "in progress").expect("marker");
        assert!(db.publish_version(&id, None, &version, &link).is_err());
        assert!(db.commit_repository(&id, None, &link).is_err());
        assert!(!root.join(".git/index.lock").exists());
        fs::remove_file(path).expect("clear marker");
    }
    assert_eq!(current(&link.tree.directory(&id).expect("path")).expect("contents"), link.fingerprint);
    assert!(link.tree.head().expect("head").is_none());
}

#[cfg(unix)]
#[test]
fn a_hook_cannot_commit_unreviewed_bytes_or_advance_the_branch() {
    use std::os::unix::fs::PermissionsExt;
    for hook in ["pre-commit", "prepare-commit-msg", "commit-msg"] {
        let (tmp, db, id, _) = fixture();
        let root = tmp.path();
        let link = db.repository(&id, None).expect("link").expect("connected");
        fs::write(root.join("code"), "staged work").expect("file");
        git(root, &["add", "code"]);
        let original = fs::read(root.join(".git/index")).expect("index");
        git(root, &["config", "core.hooksPath", ".git/hooks"]);
        fs::create_dir_all(root.join(".git/hooks")).expect("hooks");
        let path = root.join(".git/hooks").join(hook);
        fs::write(&path, "#!/bin/sh\ntouch .git/hook-ran\ngit add code\n").expect("hook");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("executable");
        assert!(db.commit_repository(&id, None, &link).is_err(), "{hook}");
        assert!(root.join(".git/hook-ran").exists());
        assert!(link.tree.head().expect("branch").is_none(), "{hook} already moved the branch");
        assert_eq!(fs::read(root.join(".git/index")).expect("index"), original);
        assert!(!root.join(".git/index.lock").exists());
    }
}

#[cfg(unix)]
#[test]
fn failed_signing_reference_hooks_and_index_installation_leave_the_branch_unchanged() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, db, id, _) = fixture();
    let root = tmp.path();
    let link = db.repository(&id, None).expect("link").expect("connected");
    git(root, &["config", "commit.gpgSign", "true"]);
    git(root, &["config", "gpg.program", "./missing-signing-program"]);
    assert!(db.commit_repository(&id, None, &link).is_err(), "must honor signing");
    assert!(link.tree.head().expect("branch").is_none());
    git(root, &["config", "commit.gpgSign", "false"]);
    git(root, &["config", "core.hooksPath", ".git/hooks"]);
    let hook = root.join(".git/hooks/reference-transaction");
    fs::create_dir_all(root.join(".git/hooks")).expect("hooks");
    fs::write(&hook, "#!/bin/sh\nif test \"$1\" = prepared; then touch .git/ref-checked; exit 1; fi\n").expect("deny");
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("executable");
    assert!(db.commit_repository(&id, None, &link).is_err());
    assert!(root.join(".git/ref-checked").exists());
    assert!(link.tree.head().expect("branch").is_none());
    assert!(!root.join(".git/index").exists());
    fs::write(&hook, "#!/bin/sh\nif test \"$1\" = prepared; then mkdir .git/index; fi\n").expect("prevent installation");
    assert!(db.commit_repository(&id, None, &link).is_err());
    assert!(root.join(".git/index").is_dir());
    assert!(link.tree.head().expect("branch").is_none());
    for path in ["index.lock", "HEAD.lock", "refs/heads/main.lock"] {
        assert!(!root.join(".git").join(path).exists(), "{path}");
    }
    fs::remove_dir(root.join(".git/index")).expect("repair");
    // Make Git's final ref rename fail after installing the prepared index.
    // Only break this throwaway fixture's files-based ref transaction.
    if root.join(".git/refs/heads").is_dir() && !root.join(".git/reftable").exists() {
        fs::write(root.join("code"), "staged separately").expect("code");
        git(root, &["add", "code"]);
        let original = fs::read(root.join(".git/index")).expect("original index");
        fs::write(&hook, "#!/bin/sh\nif test \"$1\" = prepared; then rm .git/refs/heads/main.lock; fi\n").expect("interrupt ref commit");
        let failure = db.commit_repository(&id, None, &link).expect_err("ref update failed");
        assert!(failure.to_string().contains("original index was restored"), "{failure}");
        assert_eq!(fs::read(root.join(".git/index")).expect("restored index"), original);
        assert!(link.tree.head().expect("branch").is_none());
    }
    fs::remove_file(hook).expect("remove hook");
    db.commit_repository(&id, None, &link).expect("retry");
}

#[cfg(unix)]
#[test]
fn denied_commit_leaves_the_index_and_branch_untouched() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, db, id, _) = fixture();
    let root = tmp.path();
    let link = db.repository(&id, None).expect("link").expect("connected");
    fs::write(root.join("code"), "staged work").expect("file");
    git(root, &["add", "code"]);
    let index = fs::read(root.join(".git/index")).expect("index");
    git(root, &["config", "core.hooksPath", ".git/hooks"]);
    let hook = root.join(".git/hooks/pre-commit");
    fs::create_dir_all(root.join(".git/hooks")).expect("hooks");
    fs::write(&hook, "#!/bin/sh\necho 'permission denied: PRIVATE' >&2\nexit 1\n").expect("hook");
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("executable");
    let error = db.commit_repository(&id, None, &link).expect_err("denied").to_string();
    assert!(error.contains("Access denied") && !error.contains("PRIVATE"), "{error}");
    assert_eq!(fs::read(root.join(".git/index")).expect("same index"), index);
    assert!(!root.join(".git/index.lock").exists());
    assert!(link.tree.head().expect("head").is_none());
}

#[test]
fn checkout_lock_excludes_git_switch_and_never_steals_a_foreign_lock() {
    let (tmp, db, id, version) = fixture();
    let root = tmp.path();
    let link = db.repository(&id, None).expect("link").expect("connected");
    db.commit_repository(&id, None, &link).expect("initial");
    git(root, &["branch", "identical"]);
    let held = CheckoutLock::acquire(&link.tree).expect("lock");
    assert!(!command(root).args(["switch", "identical"]).output().expect("switch").status.success());
    assert!(db.publish_version(&id, None, &version, &link).is_err());
    assert!(db.commit_repository(&id, None, &link).is_err());
    assert!(held.index.exists());
    drop(held);
    git(root, &["switch", "-q", "identical"]);
    assert!(db.publish_version(&id, None, &version, &link).is_err());
    assert!(!root.join(".git/index.lock").exists());
}

#[cfg(unix)]
#[test]
fn independent_checkout_cannot_switch_during_a_commit_hook() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, db, id, _) = fixture();
    let root = tmp.path();
    let link = db.repository(&id, None).expect("link").expect("connected");
    db.commit_repository(&id, None, &link).expect("initial");
    git(root, &["branch", "identical"]);
    let before = text(root, &["rev-parse", "HEAD"]).expect("original");
    git(root, &["config", "core.hooksPath", ".git/hooks"]);
    let hook = root.join(".git/hooks/pre-commit");
    fs::create_dir_all(root.join(".git/hooks")).expect("hooks");
    fs::write(&hook, "#!/bin/sh\nunset GIT_INDEX_FILE\nif git switch identical; then exit 1; fi\ntouch .git/hook-ran\n").expect("hook");
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("executable");
    let mut doc = db.get(&id).expect("doc").document;
    doc.metadata.page_one_name = Some("Orders".into());
    let version = db.save_version(&id, "Orders", &doc).expect("save");
    let next = db.publish_version(&id, None, &version, &link).expect("write");
    let commit = db.commit_repository(&id, None, &next).expect("commit");
    assert!(root.join(".git/hook-ran").exists());
    assert_eq!(text(root, &["rev-parse", "identical"]).expect("other"), before);
    assert_eq!(text(root, &["rev-parse", "main"]).expect("main"), commit);
}

#[test]
fn commit_is_scoped_and_never_replaces_an_existing_stage() {
    let (tmp, db, id, _) = fixture();
    let repo = tmp.path();
    let link = db.repository(&id, None).expect("link").expect("connected");
    fs::write(repo.join("code.txt"), "other work").expect("write code");
    git(repo, &["add", "code.txt"]);
    assert!(matches!(link.inspect(&id).expect("inspect").0, Status::Written));
    db.commit_repository(&id, None, &link).expect("initial design commit");
    assert_eq!(text(repo, &["ls-tree", "--name-only", "HEAD"]).expect("tree"), "design");
    assert_eq!(text(repo, &["diff", "--cached", "--name-only"]).expect("stage"), "code.txt");
    assert!(matches!(link.inspect(&id).expect("inspect").0, Status::Committed));
    let mut doc = db.get(&id).expect("current").document;
    doc.metadata.page_one_name = Some("Shipping".into());
    let version = db.save_version(&id, "New name", &doc).expect("save");
    let next = db.publish_version(&id, None, &version, &link).expect("write");
    git(repo, &["add", "design"]);
    let stage = text(repo, &["write-tree"]).expect("tree");
    assert!(matches!(next.inspect(&id).expect("inspect").0, Status::ReviewIndex));
    assert!(db.commit_repository(&id, None, &next).is_err());
    assert_eq!(stage, text(repo, &["write-tree"]).expect("same tree"));
}

#[test]
fn incoming_branch_preserves_main_edits_after_the_fork() {
    let (tmp, db, id, _) = fixture();
    let repo = tmp.path();
    let link = db.repository(&id, None).expect("link").expect("connected");
    db.commit_repository(&id, None, &link).expect("initial commit");
    git(repo, &["switch", "-qc", "feature"]);
    let agent = Db::in_memory().expect("agent");
    agent.open_repository(repo).expect("open");
    let checkout = agent.repository(&id, None).expect("link").expect("connected");
    let mut feature = agent.get(&id).expect("feature").document;
    feature.metadata.page_one_name = Some("Billing".into());
    let version = agent.save_version(&id, "New name", &feature).expect("save");
    let next = agent.publish_version(&id, None, &version, &checkout).expect("write");
    agent.commit_repository(&id, None, &next).expect("commit");
    git(repo, &["switch", "-q", "main"]);
    let node = frame_node(FrameSpec { parent: None, order: 2., name: "Help", width: 100., height: 100., left: 500., top: 0. });
    db.apply(&id, 1, &Transaction::new("Add help", vec![Operation::NodeInsert { node }]), "test").expect("insert");
    let main = db.get(&id).expect("main").document;
    let version = db.save_version(&id, "Help", &main).expect("save");
    let new_main = db.publish_version(&id, None, &version, &link).expect("write");
    db.commit_repository(&id, None, &new_main).expect("commit");
    let mut reviewed = 0;
    revisions::compare(repo, "main", "feature", |before, after| {
        assert_eq!(before.expect("common ancestor").document.nodes.len(), 1);
        assert_eq!(after.expect("feature").document.metadata.page_one_name, feature.metadata.page_one_name);
        reviewed += 1;
        Ok(())
    })
    .expect("report");
    assert_eq!(reviewed, 1);
    git(repo, &["switch", "-q", "feature"]);
    assert!(matches!(new_main.inspect(&id).expect("check").0, Status::Switched(branch) if branch == "feature"));
    let draft = db.repository_draft(&id, None, repo).expect("review").draft.expect("draft");
    let review = db.compare_draft(&id, &draft).expect("comparison");
    db.apply_draft(&id, &draft, review.main_revision, review.draft.revision, Some(&review.main_name), &BTreeMap::new()).expect("merge");
    let merged = db.get(&id).expect("merged").document;
    assert_eq!(merged.nodes, main.nodes);
    assert_eq!(merged.metadata.page_one_name, feature.metadata.page_one_name);
    assert_eq!(db.repository(&id, None).expect("connection"), Some(new_main));
}

#[test]
fn round_trip_assets_and_review_without_replacing_main() {
    let (tmp, db, id, version) = fixture();
    let folder = tmp.path().join("design").join(&id);
    let other = Db::in_memory().expect("db");
    let opened = other.open_repository(&folder).expect("open");
    assert_eq!(opened.design, id);
    let mut doc = other.get(&id).expect("doc").document;
    assert!(same(&db.version_document(&version).expect("version"), &doc));
    for image in sheet_model::assets::references(&doc) {
        assert_eq!(other.asset_bytes(&image).expect("asset"), Some(("image/png".into(), b"asset".to_vec())));
    }
    let link = other.repository(&id, None).expect("link").expect("connected");
    doc.metadata.updated_at += 25.;
    let unchanged = other.save_version(&id, "Same design", &doc).expect("save");
    let link2 = other.publish_version(&id, None, &unchanged, &link).expect("publish");
    assert_eq!(link.fingerprint, link2.fingerprint);
    doc.metadata.page_one_name = Some("From Git".into());
    let changed = other.save_version(&id, "Rename page", &doc).expect("save");
    other.publish_version(&id, None, &changed, &link2).expect("publish");
    let original = db.repository(&id, None).expect("link").expect("connected");
    assert!(db.publish_version(&id, None, &version, &original).is_err());
    let draft = db.open_repository(&folder).expect("review").draft.expect("new draft");
    assert!(db.get(&id).expect("main").document.metadata.page_one_name.is_none());
    let comparison = db.compare_draft(&id, &draft).expect("compare");
    db.apply_draft(&id, &draft, comparison.main_revision, comparison.draft.revision, Some(&comparison.main_name), &BTreeMap::new()).expect("merge");
    assert_eq!(db.get(&id).expect("main").document.metadata.page_one_name, doc.metadata.page_one_name);
    let accepted = db.repository(&id, None).expect("connection").expect("linked");
    assert_eq!(accepted.version.as_deref(), db.versions(&id).expect("versions").first().map(|v| v.id.as_str()));
}

#[test]
fn applying_an_older_draft_keeps_the_new_main_checkpoint() {
    let (tmp, db, id, _) = fixture();
    let root = tmp.path();
    let original = db.repository(&id, None).expect("main").expect("link");
    db.commit_repository(&id, None, &original).expect("commit original");
    let mut doc = db.get(&id).expect("main").document;
    doc.metadata.page_one_name = Some("Incoming".into());
    let dir = original.tree.directory(&id).expect("directory");
    Snapshot::collect(&db, doc.clone()).expect("snapshot").write(&dir).expect("incoming");
    let draft = db.open_repository(root).expect("import").draft.expect("draft");
    let review = db.compare_draft(&id, &draft).expect("compare");
    git(root, &["restore", "--", "design"]);
    doc.metadata.page_one_name = Some("New checkpoint".into());
    let version = db.save_version(&id, "Next", &doc).expect("save");
    let newer = db.publish_version(&id, None, &version, &original).expect("write new main");
    db.apply_draft(&id, &draft, review.main_revision, review.draft.revision, Some(&review.main_name), &BTreeMap::new()).expect("apply");
    assert_eq!(db.repository(&id, None).expect("link"), Some(newer.clone()));
    db.commit_repository(&id, None, &newer).expect("newer checkpoint can still be committed");
}

#[test]
fn proposed_rename_survives_edits_and_only_applies_after_review() {
    let (tmp, db, id, _) = fixture();
    let other = Db::in_memory().expect("db");
    other.open_repository(tmp.path()).expect("open");
    other.rename(&id, "Billing").expect("rename");
    let doc = other.get(&id).expect("renamed").document;
    let version = other.commit(&id, None, "Rename", &doc, true).expect("commit").expect("rename is versioned");
    let link = other.repository(&id, None).expect("link").expect("connected");
    other.publish_version(&id, None, &version.id, &link).expect("write");
    let draft = db.open_repository(tmp.path()).expect("import").draft.expect("proposal");
    // Older clients flatten both names to Main's and omit the proposal on fork.
    let legacy = db.conn.execute(
        "INSERT INTO design_draft (id,design_id,user_id,name,base_shapes,shapes,base_pages,pages,base_revision,base_canvas_document,canvas_document,created_at,updated_at)
         SELECT 'legacy-child',design_id,user_id,'Fork','[]','[]','[]','[]',base_revision,base_canvas_document,base_canvas_document,1,1 FROM design_draft WHERE id=?1",
        [&draft],
    );
    assert!(legacy.expect_err("old clients cannot silently lose the rename on fork").to_string().contains("rename"));
    let child = db.create_draft_from(&id, "Child", Some(&draft)).expect("modern fork");
    assert_eq!(child.proposed_name.as_deref(), Some("Billing"));
    assert_eq!(db.create_draft(&id, "Independent").expect("normal draft").proposed_name, None);
    let legacy = db.conn.execute("UPDATE design_draft SET status='applied', applied_at=1, applied_version_id='legacy', updated_at=1 WHERE id=?1", [&draft]);
    assert!(legacy.expect_err("old servers cannot silently discard the rename").to_string().contains("rename"));
    assert_eq!(db.design_name(&id).expect("main"), "Checkout");
    assert_eq!(db.current_draft(&id, &draft).expect("proposal").1.name, "Billing");
    let edit = Transaction::new("Edit", vec![Operation::PageSetName { name: Some("Summary".into()) }]);
    db.apply_canvas(&id, Some(&draft), 0, &edit, "agent", None).expect("edit");
    db.rename(&id, "Shop").expect("independent rename");
    let (review, base, proposed) = db.review_draft(&id, &draft).expect("review");
    assert_eq!((base.name.as_str(), proposed.name.as_str()), ("Checkout", "Billing"));
    assert_eq!(review.unresolved.len(), 1);
    let choices = [(review.unresolved[0].clone(), sheet_model::merge::Side::Branch)].into();
    assert!(db.apply_draft(&id, &draft, review.main_revision, review.draft.revision, None, &choices).is_err());
    db.rename(&id, "Store").expect("rename after review");
    assert!(db.apply_draft(&id, &draft, review.main_revision, review.draft.revision, Some(&review.main_name), &choices).is_err());
    assert_eq!(db.design_name(&id).expect("preserved"), "Store");
    let review = db.compare_draft(&id, &draft).expect("review again");
    db.apply_draft(&id, &draft, review.main_revision, review.draft.revision, Some(&review.main_name), &choices).expect("apply");
    assert_eq!(db.design_name(&id).expect("accepted"), "Billing");
    assert_eq!(db.get(&id).expect("main").document.name, "Billing");
}

#[test]
fn guards_branch_scope_and_unrelated_files() {
    let (tmp, db, id, version) = fixture();
    let link = db.repository(&id, None).expect("link").expect("connected");
    git(tmp.path(), &["switch", "-q", "-c", "feature"]);
    assert!(db.publish_version(&id, None, &version, &link).is_err());
    let draft = db.create_draft(&id, "feature").expect("draft");
    let branch = db.connect_repository(&id, Some(&draft.id), tmp.path()).expect("connect");
    assert_eq!(branch.tree.branch, "feature");
    assert!(db.publish_version(&id, Some(&draft.id), &version, &branch).is_err());
    let file = tmp.path().join("design").join(&id).join("notes.txt");
    fs::write(&file, "untouched").expect("notes");
    assert!(db.publish_version(&id, Some(&draft.id), &branch.version.clone().expect("version"), &branch).is_err());
    assert_eq!(fs::read_to_string(file).expect("notes"), "untouched");
}

#[cfg(unix)]
#[test]
fn never_follows_asset_or_design_symlinks() {
    use std::os::unix::fs::symlink;
    let (tmp, db, id, _) = fixture();
    let dir = tmp.path().join("design").join(&id);
    symlink("/etc/hosts", dir.join("assets/other")).expect("symlink");
    assert!(Snapshot::read(&dir).is_err());
    let other = tempfile::tempdir().expect("repo");
    git(other.path(), &["init", "-q", "-b", "main"]);
    symlink(tmp.path(), other.path().join("design")).expect("symlink");
    assert!(db.connect_repository(&id, None, other.path()).is_err());
}

#[test]
fn reports_new_and_removed_designs_even_from_a_nested_directory() {
    let (tmp, db, id, _) = fixture();
    let root = tmp.path();
    git(root, &["commit", "--allow-empty", "-qm", "Start"]);
    let link = db.repository(&id, None).expect("link").expect("connected");
    db.commit_repository(&id, None, &link).expect("add");
    git(root, &["rm", "-qr", "design"]);
    git(root, &["commit", "-qm", "Remove"]);
    let nested = root.join("code");
    fs::create_dir(&nested).expect("directory");
    let mut sides = vec![];
    for (a, b) in [("HEAD~2", "HEAD~1"), ("HEAD~1", "HEAD"), ("HEAD", "HEAD")] {
        revisions::compare(&nested, a, b, |before, after| {
            sides.push((before.is_some(), after.is_some()));
            Ok(())
        })
        .expect("compare commits");
    }
    assert_eq!(sides, [(false, true), (true, false)]);
}
