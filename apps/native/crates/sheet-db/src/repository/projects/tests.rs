use super::*;
use sheet_model::{
    Node, Operation, Transaction,
    frames::{FrameSpec, frame_node},
};

fn setup() -> (tempfile::TempDir, PathBuf, Db) {
    let tmp = tempfile::tempdir().expect("project");
    let root = tmp.path().canonicalize().expect("path");
    let db = Db::in_memory().expect("db");
    db.open_project(&root).expect("open");
    (tmp, root, db)
}

fn frame(name: &str) -> Node {
    frame_node(FrameSpec { parent: None, order: 1., name, width: 300., height: 100., left: 0., top: 0. })
}

fn insert(db: &Db, id: &str, node: Node) {
    let revision = db.revision(id).expect("revision").expect("design");
    db.apply(id, revision, &Transaction::new("Insert", vec![Operation::NodeInsert { node }]), "test").expect("insert");
}

fn sync(db: &Db) {
    assert!(!db.sync_projects(Scope::Everything).expect("sync"));
}

fn design(db: &Db, root: &Path, name: &str) -> String {
    let id = db.create_in_project(name, Some(root)).expect("create").id;
    insert(db, &id, frame("Hero"));
    sync(db);
    id
}

fn edit(path: &Path, from: &str, to: &str) {
    let text = fs::read_to_string(path).expect("read");
    assert!(text.contains(from), "{text}");
    fs::write(path, text.replace(from, to)).expect("write");
}

fn frame_file(dir: &Path) -> PathBuf {
    fs::read_dir(dir.join("frames")).expect("frames").next().expect("frame").expect("entry").path()
}

fn text(db: &Db, id: &str) -> String {
    db.get(id).expect("design").document.to_json()
}

fn files(db: &Db, id: &str) -> DesignFiles {
    db.design_files(id).expect("files").expect("linked")
}

#[test]
fn edits_reach_readable_folders_and_only_touch_changed_files() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home Page!");
    let dir = root.join("designs/home-page");
    assert_eq!(files(&db, &id).path(), Some(dir.clone()));
    let before = fs::metadata(dir.join("styles.json")).expect("styles").modified().expect("time");
    insert(&db, &id, frame("Footer"));
    sync(&db);
    assert_eq!(fs::read_dir(dir.join("frames")).expect("frames").count(), 2);
    assert_eq!(fs::metadata(dir.join("styles.json")).expect("styles").modified().expect("time"), before);
    assert_eq!(design(&db, &root, "home page").len(), id.len());
    assert!(root.join("designs/home-page-2").is_dir(), "a second design never shares a folder");
}

#[test]
fn an_untouched_untitled_design_leaves_no_files() {
    let (_tmp, root, db) = setup();
    db.create_in_project("Untitled", Some(&root)).expect("create");
    sync(&db);
    assert!(!root.join("designs").exists());
}

#[test]
fn changed_files_replace_the_canvas_and_keep_unsynced_edits_as_a_copy() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home");
    let dir = root.join("designs/home");
    edit(&frame_file(&dir), "300px", "640px");
    sync(&db);
    assert!(text(&db, &id).contains("640px"));
    let copies = || db.list(Listing::Active).expect("designs").into_iter().filter(|d| d.name.ends_with("(unsaved edits)")).collect::<Vec<_>>();
    assert!(copies().is_empty(), "nothing was unsynced");

    edit(&frame_file(&dir), "640px", "720px");
    insert(&db, &id, frame("Lost otherwise"));
    sync(&db);
    let now = text(&db, &id);
    assert!(now.contains("720px") && !now.contains("Lost otherwise"), "files win");
    assert_eq!(copies().len(), 1);
    assert!(text(&db, &copies()[0].id).contains("Lost otherwise"));
    let revision = db.revision(&id).expect("revision");
    sync(&db);
    assert_eq!(db.revision(&id).expect("revision"), revision, "a settled design stays put");
}

#[test]
fn unreadable_files_are_reported_and_never_overwritten() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home");
    let file = frame_file(&root.join("designs/home"));
    let good = fs::read(&file).expect("read");
    fs::write(&file, "<<<<<<< HEAD\n{}").expect("conflict");
    insert(&db, &id, frame("Local"));
    sync(&db);
    assert!(files(&db, &id).conflicted());
    assert_eq!(fs::read_to_string(&file).expect("read"), "<<<<<<< HEAD\n{}");
    assert!(text(&db, &id).contains("Local"));
    fs::write(&file, good).expect("resolve");
    sync(&db);
    assert_eq!(files(&db, &id).error, None);
    assert_eq!(fs::read_dir(root.join("designs/home/frames")).expect("frames").count(), 2, "the edit syncs once the conflict is gone");
}

#[test]
fn renames_move_the_folder_in_both_directions() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home");
    fs::write(root.join("designs/home/notes.md"), "mine").expect("note");
    db.rename(&id, "Landing").expect("rename");
    sync(&db);
    assert!(!root.join("designs/home").exists());
    assert_eq!(fs::read_to_string(root.join("designs/landing/notes.md")).expect("note"), "mine");
    fs::rename(root.join("designs/landing"), root.join("designs/start")).expect("move");
    sync(&db);
    insert(&db, &id, frame("Footer"));
    sync(&db);
    assert_eq!(files(&db, &id).folder.as_deref(), Some("start"), "a folder renamed by hand keeps its name");
    assert!(!root.join("designs/landing").exists());
}

#[test]
fn a_removed_folder_hides_the_design_until_it_returns() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home");
    let away = root.join("away");
    fs::rename(root.join("designs/home"), &away).expect("switch branch");
    sync(&db);
    assert!(files(&db, &id).missing);
    assert!(db.project_heads().expect("heads").is_empty());
    insert(&db, &id, frame("Edited while away"));
    sync(&db);
    assert!(!root.join("designs/home").exists(), "never resurrect files another branch removed");
    fs::rename(&away, root.join("designs/home")).expect("switch back");
    sync(&db);
    assert_eq!(db.project_heads().expect("heads").len(), 1);
    fs::remove_dir_all(root.join("designs/home")).expect("remove");
    sync(&db);
    db.restore_design_files(&id).expect("restore");
    assert!(root.join("designs/home/document.json").is_file());
}

#[test]
fn restored_project_rejects_upload_keys_from_a_deleted_design() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home");
    let upload = |key| db.create_live_asset_once(&id, key, "Cover", "image/png", b"pixels");
    let (original, _) = upload("first").unwrap();
    db.delete_confirmed(&id).unwrap();
    db.open_project(&root).unwrap();
    assert!(db.live_design_revision(&id).unwrap().is_some());
    let stamp = db.asset_stamp().unwrap();
    assert!(upload("first").is_err());
    assert_eq!(db.asset_stamp().unwrap(), stamp);
    let (fresh, duplicate) = upload("new").unwrap();
    assert!(!duplicate);
    assert_ne!(fresh, original);
    assert_eq!(upload("new").unwrap(), (fresh, true));
}

#[test]
fn a_clone_opens_with_its_images_in_a_fresh_library() {
    let (_tmp, root, db) = setup();
    let id = db.create_in_project("Home", Some(&root)).expect("create").id;
    let asset = db.create_asset(Some(&id), "a.png", "image/png", b"pixels").expect("asset");
    let mut node = frame("Hero");
    if let Node::Element(n) = &mut node {
        n.styles.insert("background-image".into(), format!("url(asset:{asset})"));
    }
    insert(&db, &id, node);
    sync(&db);
    let other = Db::in_memory().expect("db");
    other.open_project(&root.join("designs/home")).expect("open from inside");
    assert_eq!(other.current_project().expect("project").expect("current").root, root);
    assert_eq!(other.asset_bytes(&asset).expect("asset").expect("image").1, b"pixels");
    assert!(same(&other.get(&id).expect("design").document, &db.get(&id).expect("design").document));

    fs::write(root.join("designs/home").join(asset_path(&asset).expect("path")), b"sharper").expect("replace");
    sync(&other);
    assert_eq!(other.asset_bytes(&asset).expect("asset").expect("image").1, b"sharper");
}

#[test]
fn a_folder_saved_without_an_image_it_names_with_spaces_still_opens() {
    let (_tmp, root, db) = setup();
    let id = db.create_in_project("Home", Some(&root)).expect("create").id;
    let mut node = frame("Hero");
    if let Node::Element(n) = &mut node {
        n.styles.insert("background-image".into(), "url(' /api/asset/asset_padded ')".into());
    }
    insert(&db, &id, node);
    sync(&db);
    let other = Db::in_memory().expect("db");
    other.open_project(&root).expect("open");
    assert!(text(&other, &id).contains("asset_padded"));
}

#[test]
fn a_replaced_image_leaves_designs_that_sync_does_not_count_alone() {
    let (_tmp, root, db) = setup();
    let id = db.create_in_project("Home", Some(&root)).expect("create").id;
    let asset = db.create_asset(Some(&id), "a.png", "image/png", b"pixels").expect("asset");
    let using = |image: String| {
        let mut node = frame("Hero");
        if let Node::Element(n) = &mut node { n.styles.insert("background-image".into(), image); }
        node
    };
    insert(&db, &id, using(format!("url(asset:{asset})")));
    sync(&db);
    let spaced = db.create("Spaced").expect("create").id;
    insert(&db, &spaced, using(format!("url(' asset:{asset} ')")));
    let before = (db.revision(&spaced).expect("revision"), text(&db, &spaced));
    assert_eq!(db.asset_users(&asset).expect("users").len(), 2);

    fs::write(root.join("designs/home").join(asset_path(&asset).expect("path")), b"sharper").expect("replace");
    sync(&db);
    assert_eq!(db.asset_bytes(&asset).expect("asset").expect("image").1, b"sharper");
    assert_eq!((db.revision(&spaced).expect("revision"), text(&db, &spaced)), before);
}

#[test]
fn a_replaced_image_is_kept_for_a_design_that_also_names_it_in_escapes() {
    let (_tmp, root, db) = setup();
    let id = db.create_in_project("Home", Some(&root)).expect("create").id;
    let asset = db.create_asset(Some(&id), "a.png", "image/png", b"pixels").expect("asset");
    let using = |shader: Option<String>| {
        let mut node = frame("Hero");
        if let Node::Element(n) = &mut node {
            n.styles.insert("background-image".into(), format!("url(asset:{asset})"));
            n.attributes.extend(shader.map(|params| ("data-shader-params".into(), params)));
        }
        node
    };
    insert(&db, &id, using(None));
    sync(&db);
    let other = db.create("Other").expect("create").id;
    insert(&db, &other, using(Some(format!(r#"{{"image":"/api/asset/{}"}}"#, asset.replacen("asset", r"\u0061sset", 1)))));

    fs::write(root.join("designs/home").join(asset_path(&asset).expect("path")), b"sharper").expect("replace");
    sync(&db);
    let doc = db.get(&other).expect("design").document;
    let kept: Vec<_> = assets::references(&doc).into_iter().filter(|id| *id != asset).collect();
    assert_eq!(kept.len(), 1, "{}", doc.to_json());
    assert_eq!(db.asset_bytes(&kept[0]).expect("asset").expect("image").1, b"pixels");
    assert_eq!(db.asset_owner(&kept[0]).expect("owner"), Some(Some(other)));
}

#[test]
fn an_interrupted_write_finishes_instead_of_loading_half_a_design() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home");
    let dir = root.join("designs/home");
    let base = scan(&dir).expect("scan").expect("files");
    let link = || db.link(&id, false).expect("link").expect("link");
    let mut before = link();
    insert(&db, &id, frame("Footer"));
    sync(&db);
    let full = scan(&dir).expect("scan").expect("files");
    // Stop after the new frame landed but before the library recorded it.
    before.pending = Some(full.clone());
    db.save_link(&before).expect("rewind");
    let added: Vec<_> = full.keys().filter(|k| !base.contains_key(*k)).collect();
    assert_eq!(added.len(), 1);
    fs::remove_file(dir.join(added[0])).expect("half written");
    sync(&db);
    assert_eq!(scan(&dir).expect("scan").expect("files"), full);
    assert!(text(&db, &id).contains("Footer"));
    assert!(link().pending.is_none());
}

#[test]
fn a_second_checkout_takes_over_only_when_opened() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home");
    let tmp = tempfile::tempdir().expect("worktree");
    let other = tmp.path().canonicalize().expect("path");
    let copy = other.join("designs/home/frames");
    fs::create_dir_all(&copy).expect("folder");
    for path in scan(&root.join("designs/home")).expect("scan").expect("files").keys() {
        fs::copy(root.join("designs/home").join(path), other.join("designs/home").join(path)).expect("copy");
    }
    edit(&frame_file(&other.join("designs/home")), "300px", "999px");
    db.open_project(&other).expect("open worktree");
    assert_eq!(files(&db, &id).root, other);
    assert!(text(&db, &id).contains("999px"));
    sync(&db);
    assert_eq!(files(&db, &id).root, other, "background syncs do not move it back");
    assert!(fs::read_to_string(frame_file(&root.join("designs/home"))).expect("read").contains("300px"));
}

#[test]
fn deleting_removes_synced_files_but_not_the_users() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home");
    let kept = design(&db, &root, "Kept");
    fs::write(root.join("designs/kept/notes.md"), "mine").expect("note");
    db.delete_with_files(&id).expect("delete");
    db.delete_with_files(&kept).expect("delete");
    sync(&db);
    assert!(!root.join("designs/home").exists());
    assert_eq!(fs::read_dir(root.join("designs/kept")).expect("kept").count(), 1);
    assert!(db.project_heads().expect("heads").is_empty(), "deleted designs do not come back");
}

#[test]
fn a_design_with_unseen_file_changes_is_not_deleted_and_an_archived_one_stays_gone() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home");
    edit(&frame_file(&root.join("designs/home")), "300px", "640px");
    assert!(db.delete_with_files(&id).expect_err("changed files").to_string().contains("designs/home"));
    assert!(root.join("designs/home/document.json").is_file());
    sync(&db);
    assert!(text(&db, &id).contains("640px"), "the design and its new files are still here");

    db.set_archived(&id, true).expect("archive");
    db.delete_with_files(&id).expect("delete");
    sync(&db);
    assert!(!root.join("designs/home").exists());
    assert!(db.project_heads().expect("heads").is_empty());
}

#[test]
fn a_running_git_operation_is_left_alone() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home");
    fs::create_dir(root.join(".git")).expect("git");
    fs::write(root.join(".git/index.lock"), "").expect("lock");
    insert(&db, &id, frame("Footer"));
    assert!(db.sync_projects(Scope::Everything).expect("sync"), "asks to retry");
    assert_eq!(fs::read_dir(root.join("designs/home/frames")).expect("frames").count(), 1);
    fs::remove_file(root.join(".git/index.lock")).expect("unlock");
    sync(&db);
    assert_eq!(fs::read_dir(root.join("designs/home/frames")).expect("frames").count(), 2);
}

#[test]
fn the_worker_syncs_both_ways() {
    let library = tempfile::tempdir().expect("library");
    let tmp = tempfile::tempdir().expect("project");
    let root = tmp.path().canonicalize().expect("path");
    let path = library.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    db.open_project(&root).expect("open");
    let _worker = SyncWorker::start(&path).expect("worker");
    let until = |done: &dyn Fn() -> bool| {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(std::time::Instant::now() < end, "timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let id = db.create_in_project("Home", Some(&root)).expect("create").id;
    insert(&db, &id, frame("Hero"));
    let revision = db.revision(&id).expect("revision");
    let synced = || db.link(&id, false).expect("link").is_some_and(|l| l.revision == revision);
    until(&synced);
    edit(&frame_file(&root.join("designs/home")), "300px", "512px");
    until(&|| text(&db, &id).contains("512px"));
}

#[cfg(unix)]
#[test]
fn project_operations_accept_symlinked_paths() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let real = tmp.path().join("real");
    let alias = tmp.path().join("alias");
    fs::create_dir(&real).expect("dir");
    std::os::unix::fs::symlink(&real, &alias).expect("symlink");
    let db = Db::in_memory().expect("db");

    let opened = db.open_project(&alias).expect("open via symlink");
    assert_eq!(opened.root, real.canonicalize().expect("canonical"));

    let created = db.create_in_project("Card", Some(&alias)).expect("create via symlink");
    let loose = db.create("Moved").expect("library design");
    db.add_to_project(&loose.id, &alias).expect("add via symlink");
    assert_eq!(db.heads_in(Some(&alias)).expect("heads via symlink").len(), 2);

    db.set_current_project(None).expect("clear current");
    assert!(db.current_project().expect("none").is_none());
    db.set_current_project(Some(&alias)).expect("select via symlink");
    assert_eq!(db.current_project().expect("selected").map(|p| p.root), Some(opened.root));

    db.close_project(&alias).expect("close via symlink");
    assert!(db.projects().expect("closed").is_empty());
    assert!(db.design_files(&created.id).expect("unlinked").is_none());

    // A stored project root that is later replaced by a symlink to another open project must still
    // resolve to itself rather than redirecting operations to the other project.
    let dir_a = tmp.path().join("project_a");
    let dir_b = tmp.path().join("project_b");
    fs::create_dir(&dir_a).expect("dir a");
    fs::create_dir(&dir_b).expect("dir b");
    let proj_a = db.open_project(&dir_a).expect("open a");
    let proj_b = db.open_project(&dir_b).expect("open b");
    let b_design = db.create_in_project("Keep", Some(&proj_b.root)).expect("create in b");
    fs::remove_dir_all(&proj_a.root).expect("remove a");
    std::os::unix::fs::symlink(&proj_b.root, &proj_a.root).expect("replace a with symlink to b");
    db.close_project(&proj_a.root).expect("close a");
    let remaining = db.projects().expect("remaining");
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].root, proj_b.root);
    assert!(db.design_files(&b_design.id).expect("b design still linked").is_some());
}

#[test]
fn edits_sync_only_changed_links_and_a_full_scan_leaves_open_snapshots_resident() {
    let (_tmp, root, db) = setup();
    let mut ids = Vec::new();
    for i in 0..8 {
        let id = db.create_in_project(&format!("Design {i}"), Some(&root)).expect("create").id;
        insert(&db, &id, frame("Card"));
        ids.push(id);
    }
    assert!(!db.sync_projects(Scope::Edits).expect("write files"));
    let (version, original) = db.current_design(&ids[0]).expect("first design");
    sync(&db);
    assert!(Arc::ptr_eq(&original, &db.snapshot_at(&ids[0], version.revision).expect("still resident")));
    db.rename(&ids[1], "Special").expect("rename");
    insert(&db, &ids[2], frame("Note"));
    db.set_archived(&ids[3], true).expect("archive");
    let edits = db.edited().expect("changes");
    assert_eq!(edits.len(), 2);
    assert!(edits.contains(&ids[1]) && edits.contains(&ids[2]));
    assert!(!db.sync_projects(Scope::Edits).expect("sync changes"));
    assert!(db.edited().expect("all synced").is_empty());
    assert_eq!(db.design_version(&ids[1]).expect("version"), (1, "Special".to_owned()));
    assert!(root.join("designs/special/document.json").is_file());
    assert!(db.link(&ids[3], true).expect("active").is_none());
    assert!(db.link(&ids[3], false).expect("archived").is_some());
}

#[test]
fn a_different_design_in_a_moved_designs_old_folder_is_adopted_in_the_same_pass() {
    // The new folder sorts before the old one, then after it.
    for moved in ["about", "start"] {
        let (_tmp, root, db) = setup();
        let id = design(&db, &root, "Home");
        let (_other_tmp, other_root, other) = setup();
        let replacement = design(&other, &other_root, "Home");
        fs::rename(root.join("designs/home"), root.join("designs").join(moved)).expect("move");
        fs::rename(other_root.join("designs/home"), root.join("designs/home")).expect("replace");
        sync(&db);
        assert_eq!(files(&db, &id).folder.as_deref(), Some(moved));
        assert_eq!(files(&db, &replacement).folder.as_deref(), Some("home"), "moved to {moved}");
        assert_eq!(db.project_heads().expect("heads").len(), 2);
    }
}

#[test]
fn a_chain_of_moved_folders_still_leaves_room_for_a_new_design() {
    let (_tmp, root, db) = setup();
    let (first, second) = (design(&db, &root, "A"), design(&db, &root, "B"));
    let (_other_tmp, other_root, other) = setup();
    let replacement = design(&other, &other_root, "B");
    let at = |name: &str| root.join("designs").join(name);
    fs::rename(at("a"), at("c")).expect("a to c");
    fs::rename(at("b"), at("a")).expect("b to a");
    fs::rename(other_root.join("designs/b"), at("b")).expect("new b");
    sync(&db);
    for (id, folder) in [(&first, "c"), (&second, "a"), (&replacement, "b")] {
        assert_eq!(files(&db, id).folder.as_deref(), Some(folder));
    }
}
