use super::*;
use crate::repository::tests::{as_version_1, commit, git, replace_image};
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

    replace_image(&root.join("designs/home"), &asset, b"sharper");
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

    replace_image(&root.join("designs/home"), &asset, b"sharper");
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

    replace_image(&root.join("designs/home"), &asset, b"sharper");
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

/// A file's path and contents, for every file in a design's folder.
fn on_disk(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    scan(dir).expect("scan").expect("files").into_keys().map(|path| (path.clone(), fs::read(dir.join(path)).expect("file"))).collect()
}

fn header(dir: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(dir.join("document.json")).expect("header")).expect("json")
}

fn picture(asset: &str) -> Node {
    let mut node = frame("Home");
    if let Node::Element(n) = &mut node {
        n.styles.insert("background-image".into(), format!("url(asset:{asset})"));
    }
    node
}

/// A design with a frame for each of the images `bytes`.
fn pictures(db: &Db, root: &Path, bytes: &[&[u8]]) -> (String, Vec<String>, PathBuf) {
    let id = db.create_in_project("Home", Some(root)).expect("create").id;
    let assets: Vec<_> = bytes.iter().map(|bytes| db.create_asset(Some(&id), "icon.svg", "image/svg+xml", bytes).expect("asset")).collect();
    for asset in &assets {
        insert(db, &id, picture(asset));
    }
    sync(db);
    (id, assets, root.join("designs/home"))
}

#[test]
fn images_with_the_same_contents_share_one_file() {
    let (_tmp, root, db) = setup();
    let (id, assets, dir) = pictures(&db, &root, &[b"icon", b"icon", b"photo"]);
    assert_eq!(fs::read_dir(dir.join("assets")).expect("assets").count(), 2);
    let shared = format!("assets/sha256-{}", digest(b"icon"));
    assert_eq!(fs::read(dir.join(&shared)).expect("file"), b"icon");
    assert_eq!(header(&dir)["format"], 2);
    assert_eq!(header(&dir)["assets"][&assets[0]], format!("image/svg+xml;sha256={}", digest(b"icon")));

    let clone = Db::in_memory().expect("db");
    clone.open_project(&root).expect("open");
    assert_eq!(files(&clone, &id).error, None);
    for (asset, bytes) in assets.iter().zip([b"icon".as_slice(), b"icon", b"photo"]) {
        assert_eq!(clone.asset_bytes(asset).expect("read").expect("asset"), ("image/svg+xml".into(), bytes.to_vec()));
    }

    // The file stays for as long as one of them is there.
    for (asset, there) in [(&assets[0], true), (&assets[1], false)] {
        let doc = db.get(&id).expect("design").document;
        let layer = doc.nodes.values().find(|n| serde_json::to_string(n).expect("json").contains(asset.as_str())).expect("layer").id().to_owned();
        let revision = db.revision(&id).expect("revision").expect("design");
        db.apply(&id, revision, &Transaction::new("Delete", vec![Operation::NodeDelete { id: layer }]), "test").expect("delete");
        sync(&db);
        assert_eq!(dir.join(&shared).is_file(), there);
    }
}

#[test]
fn replacing_one_of_two_equal_images_leaves_the_other() {
    let (_tmp, root, db) = setup();
    let (id, assets, dir) = pictures(&db, &root, &[b"icon", b"icon"]);
    replace_image(&dir, &assets[0], b"sharper");
    sync(&db);
    assert_eq!(files(&db, &id).error, None);
    let image = |asset: &str| db.asset_bytes(asset).expect("read").expect("asset").1;
    assert_eq!((image(&assets[0]), image(&assets[1])), (b"sharper".to_vec(), b"icon".to_vec()));
    // Pointing an ID at a file that is already there is a change as well.
    replace_image(&dir, &assets[1], b"sharper");
    sync(&db);
    assert_eq!(image(&assets[1]), b"sharper");
    assert_eq!(fs::read_dir(dir.join("assets")).expect("assets").count(), 1);
}

#[test]
fn a_layer_says_its_id_once() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home");
    let dir = root.join("designs/home");
    let layers: serde_json::Value = serde_json::from_slice(&fs::read(frame_file(&dir)).expect("frame")).expect("json");
    assert!(layers.as_object().expect("layers").values().all(|layer| layer.get("id").is_none() && layer["kind"].is_string()));
    let clone = Db::in_memory().expect("db");
    clone.open_project(&root).expect("open");
    assert!(same(&clone.get(&id).expect("design").document, &db.get(&id).expect("design").document));

    // A merge with a branch in version 1 can bring layers that say it.
    let key = layers.as_object().expect("layers").keys().next().expect("layer").clone();
    edit(&frame_file(&dir), &format!("\"{key}\": {{"), &format!("\"{key}\": {{\n    \"id\": \"{key}\","));
    sync(&db);
    assert_eq!(files(&db, &id).error, None);
    edit(&frame_file(&dir), &format!("\"id\": \"{key}\""), "\"id\": \"another\"");
    sync(&db);
    assert!(files(&db, &id).error.expect("error").contains("Invalid or duplicate layer"));
}

#[test]
fn a_folder_keeps_its_version_until_it_is_upgraded() {
    let (_tmp, root, db) = setup();
    let (id, assets, dir) = pictures(&db, &root, &[b"icon", b"icon"]);
    let current = on_disk(&dir);
    as_version_1(&dir);
    let old = on_disk(&dir);
    assert_eq!((header(&dir)["format"].as_u64(), old.keys().filter(|f| f.starts_with("assets/root-")).count()), (Some(1), 2));
    fs::write(dir.join("notes.md"), "mine").expect("note");
    sync(&db);
    assert_eq!((files(&db, &id).error, on_disk(&dir)), (None, old.clone()));

    // An edit changes the frame and nothing else.
    insert(&db, &id, frame("Later"));
    sync(&db);
    let edited = on_disk(&dir);
    assert!(old.iter().all(|(path, bytes)| path == "document.json" || edited.get(path) == Some(bytes)));
    assert_eq!(header(&dir)["format"], 1);
    let doc = db.get(&id).expect("design").document;

    assert_eq!(db.upgrade_project(&root).expect("upgrade"), ["home"]);
    let upgraded = on_disk(&dir);
    assert!(current.iter().all(|(path, bytes)| path == "document.json" || upgraded.get(path) == Some(bytes)));
    assert_eq!((header(&dir)["format"].as_u64(), upgraded.keys().filter(|f| f.starts_with("assets/")).count()), (Some(2), 1));
    assert_eq!(fs::read_to_string(dir.join("notes.md")).expect("note"), "mine");
    assert!(db.upgrade_project(&root).expect("again").is_empty());

    let clone = Db::in_memory().expect("db");
    clone.open_project(&root).expect("open");
    assert!(same(&clone.get(&id).expect("design").document, &doc));
    assert!(assets.iter().all(|asset| clone.has_asset(asset, "image/svg+xml", b"icon").expect("read")));
}

#[test]
fn an_upgrade_writes_nothing_when_a_design_is_not_in_sync() {
    let (_tmp, root, db) = setup();
    let ids = ["Home", "Other"].map(|name| design(&db, &root, name));
    let dirs = ["home", "other"].map(|folder| root.join("designs").join(folder));
    dirs.iter().for_each(|dir| as_version_1(dir));
    sync(&db);
    edit(&dirs[1].join("styles.json"), "{}", "{");
    let before = dirs.each_ref().map(|dir| on_disk(dir));
    assert!(db.upgrade_project(&root).expect_err("broken").to_string().contains("designs/other is not in sync"));
    assert_eq!(dirs.each_ref().map(|dir| on_disk(dir)), before);
    assert_eq!(files(&db, &ids[0]).error, None);
}

fn repository(root: &Path) {
    git(root, &["init", "-q", "-b", "main"]);
    for (key, value) in [("user.name", "Sheet Test"), ("user.email", "sheet@example.test"), ("commit.gpgsign", "false"), ("core.hooksPath", ".git/no-hooks")] {
        git(root, &["config", key, value]);
    }
}

fn image_file(dir: &Path, bytes: &[u8]) -> PathBuf {
    dir.join(format!("assets/sha256-{}", digest(bytes)))
}

fn image_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir.join("assets")).expect("assets").map(|e| format!("assets/{}", e.expect("entry").file_name().to_string_lossy())).collect();
    names.sort();
    names
}

#[test]
fn a_file_or_link_in_the_place_of_an_image_is_reported_and_stays() {
    let (_tmp, root, db) = setup();
    let id = design(&db, &root, "Home");
    let dir = root.join("designs/home");
    let file = image_file(&dir, b"icon");
    fs::create_dir_all(dir.join("assets")).expect("folder");
    fs::write(&file, "mine").expect("file");
    let asset = db.create_asset(Some(&id), "icon.svg", "image/svg+xml", b"icon").expect("asset");
    insert(&db, &id, picture(&asset));
    sync(&db);
    assert!(files(&db, &id).error.expect("error").contains("Move it out"));
    assert_eq!(fs::read(&file).expect("file"), b"mine");
    fs::remove_file(&file).expect("move");
    sync(&db);
    assert_eq!(fs::read(&file).expect("file"), b"icon");
    #[cfg(unix)]
    {
        fs::rename(&file, root.join("elsewhere")).expect("move");
        std::os::unix::fs::symlink(root.join("elsewhere"), &file).expect("link");
        sync(&db);
        insert(&db, &id, frame("Later"));
        sync(&db);
        assert!(files(&db, &id).error.is_some());
        assert!(file.symlink_metadata().expect("link").is_symlink());
    }
}

#[test]
fn an_upgrade_that_stopped_after_the_header_removes_the_old_images() {
    let (_tmp, root, db) = setup();
    let (id, _, dir) = pictures(&db, &root, &[b"icon", b"photo"]);
    let new = on_disk(&dir);
    as_version_1(&dir);
    sync(&db);
    let mut link = db.link(&id, true).expect("read").expect("link");
    link.pending = Some(new.iter().map(|(path, bytes)| (path.clone(), digest(bytes))).collect());
    db.save_link(&link).expect("save");
    new.iter().for_each(|(path, bytes)| fs::write(dir.join(path), bytes).expect("write"));
    sync(&db);
    assert_eq!(files(&db, &id).error, None);
    assert_eq!(image_names(&dir).len(), 2);
}

#[test]
fn an_upgrade_writes_nothing_when_one_design_cannot_be_written() {
    let (_tmp, root, db) = setup();
    for name in ["A", "B", "C"] {
        design(&db, &root, name);
    }
    let id = db.list(Listing::Active).expect("designs").into_iter().max_by(|a, b| a.id.cmp(&b.id)).expect("design").id;
    let asset = db.create_asset(Some(&id), "icon.svg", "image/svg+xml", b"icon").expect("asset");
    insert(&db, &id, picture(&asset));
    sync(&db);
    let dirs = ["a", "b", "c"].map(|folder| root.join("designs").join(folder));
    dirs.iter().for_each(|dir| as_version_1(dir));
    sync(&db);
    let refuses = || {
        assert!(db.upgrade_project(&root).expect_err("one can't").to_string().contains("nothing was upgraded"));
        assert!(dirs.iter().all(|dir| !dir.join("document.json").exists() || header(dir)["format"] == 1));
    };
    // A file in the way, a design whose header is gone, and an image that isn't in the library.
    let folder = db.design_files(&id).expect("read").expect("files").path().expect("folder");
    fs::write(image_file(&folder, b"icon"), "mine").expect("write");
    refuses();
    fs::remove_file(image_file(&folder, b"icon")).expect("move");
    fs::rename(folder.join("document.json"), root.join("aside")).expect("move");
    refuses();
    fs::rename(root.join("aside"), folder.join("document.json")).expect("move back");
    sync(&db);
    db.delete_asset(&asset).expect("delete");
    refuses();
}

#[test]
fn a_header_with_conflict_markers_still_says_its_version() {
    let tmp = tempfile::tempdir().expect("folder");
    let version = |header: &str| {
        fs::write(tmp.path().join("document.json"), header).expect("header");
        written_format(tmp.path())
    };
    assert_eq!(version("{\n  \"format\": 1,\n<<<<<<< ours\n  \"name\": \"A\",\n=======\n>>>>>>> theirs\n}\n").expect("one"), 1);
    assert_eq!(version("{\n<<<<<<< ours\n  \"format\": 2,\n=======\n  \"format\": 1,\n>>>>>>> theirs\n}\n").expect("both"), 2);
    assert!(version("{\n  \"format\": 3\n}\n").is_err());
}

fn fresh(root: &Path) -> Db {
    let db = Db::in_memory().expect("db");
    db.open_project(root).expect("open");
    db
}

#[test]
fn an_image_file_with_other_contents_is_reported_and_nothing_is_written() {
    // Edited by hand, cut short, and not fetched by Git LFS.
    for found in ["sharper", "ic", "", "version https://git-lfs.github.com/spec/v1\n"] {
        let (_tmp, root, db) = setup();
        let (id, assets, dir) = pictures(&db, &root, &[b"icon"]);
        let file = image_file(&dir, b"icon");
        fs::write(&file, found).expect("edit");
        insert(&db, &id, frame("Later"));
        let before = on_disk(&dir);
        sync(&db);
        assert!(files(&db, &id).error.is_some() && files(&fresh(&root), &id).error.is_some());
        assert_eq!((on_disk(&dir), db.asset_bytes(&assets[0]).expect("read").expect("asset").1), (before, b"icon".to_vec()));
        fs::write(&file, b"icon").expect("restore");
        sync(&db);
        assert_eq!(files(&db, &id).error, None);
    }
}

#[test]
fn line_endings_that_git_changes_do_not_change_an_svg() {
    let one = "<svg>\n</svg>\n";
    for (saved, unix) in [(one, one), ("<svg>\r\n</svg>\r\n", one), ("<svg>\r\n</svg>\n", one), ("<svg>\r\r\n</svg>\n", "<svg>\n\n</svg>\n"), ("<svg>\r</svg>\n", one)] {
        let (_tmp, root, db) = setup();
        let (id, assets, dir) = pictures(&db, &root, &[saved.as_bytes()]);
        let file = image_file(&dir, unix.as_bytes());
        assert_eq!(fs::read_to_string(&file).expect("file"), unix);
        fs::write(&file, unix.replace('\n', "\r\n")).expect("checkout on Windows");
        sync(&db);
        let clone = fresh(&root);
        assert_eq!((files(&db, &id).error, files(&clone, &id).error), (None, None));
        assert_eq!(clone.asset_bytes(&assets[0]).expect("read").expect("asset").1, unix.as_bytes());
        assert_eq!(db.asset_bytes(&assets[0]).expect("read").expect("asset").1, saved.as_bytes(), "the library's image is the same one");
    }
}

#[test]
fn a_design_without_all_its_files_loads_and_is_not_written_to() {
    let (_tmp, root, db) = setup();
    let (id, assets, dir) = pictures(&db, &root, &[b"one", b"two"]);
    let full = on_disk(&dir);
    let second = full.iter().find(|(path, bytes)| path.starts_with("frames/") && String::from_utf8_lossy(bytes).contains(&assets[1])).expect("frame").0;
    // A tool is still copying: the first image and the second frame are not there yet.
    fs::remove_file(image_file(&dir, b"one")).expect("remove");
    fs::remove_file(dir.join(second)).expect("remove");
    let partial = fs::read_dir(dir.join("assets")).expect("assets").count();
    sync(&db);
    assert_eq!((files(&db, &id).error, fs::read_dir(dir.join("assets")).expect("assets").count()), (None, partial));
    fs::write(image_file(&dir, b"one"), b"one").expect("copy");
    fs::write(dir.join(second), &full[second]).expect("copy");
    sync(&db);
    assert_eq!((files(&db, &id).error, on_disk(&dir)), (None, full));
    assert_eq!(db.list(Listing::Active).expect("designs").len(), 1, "nothing was unsaved");
}

#[test]
fn an_image_that_a_merge_removed_is_found_in_the_history() {
    let (_tmp, root, db) = setup();
    repository(&root);
    for (key, value) in [("log.follow", "true"), ("diff.relative", "true"), ("log.showRoot", "false")] {
        git(&root, &["config", key, value]);
    }
    let (id, assets, dir) = pictures(&db, &root, &[b"icon"]);
    commit(&root, "Add in the first commit");
    let file = image_file(&dir, b"icon");
    let lose = || {
        fs::remove_file(&file).expect("remove");
        commit(&root, "Lose the file");
    };
    let opens = || {
        let clone = fresh(&root);
        assert_eq!(files(&clone, &id).error, None);
        assert_eq!(clone.asset_bytes(&assets[0]).expect("read").expect("asset").1, b"icon");
        let head = crate::repository::history::resolved_head(&root).expect("head").expect("commit");
        assert_eq!(crate::repository::history::at(&root, "home", &id, &head).expect("read").expect("design").assets[&assets[0]].1[..], *b"icon");
        clone
    };
    lose();
    let clone = opens();
    assert!(!file.exists(), "opening a design writes nothing");
    insert(&clone, &id, frame("Later"));
    sync(&clone);
    assert_eq!(fs::read(&file).expect("the next edit writes it"), b"icon");
    git(&root, &["checkout", "-q", "."]);
    git(&root, &["clean", "-qfd"]);

    // Someone put other bytes under the name, and took them out again.
    fs::create_dir_all(dir.join("assets")).expect("folder");
    fs::write(&file, "another").expect("write");
    commit(&root, "Mix up");
    lose();
    opens();

    // Only a side that a merge did not follow has it.
    git(&root, &["switch", "-q", "--orphan", "other"]);
    git(&root, &["commit", "-q", "--allow-empty", "-m", "Start again"]);
    git(&root, &["merge", "-q", "--no-ff", "--no-edit", "--allow-unrelated-histories", "main"]);
    git(&root, &["branch", "-qD", "main"]);
    opens();
}

#[test]
fn an_image_first_added_by_a_merge_is_found_in_the_history() {
    let (_tmp, root, db) = setup();
    repository(&root);
    let id = design(&db, &root, "Home");
    commit(&root, "Base");
    git(&root, &["switch", "-qc", "side"]);
    git(&root, &["commit", "-q", "--allow-empty", "-m", "Side"]);
    git(&root, &["switch", "-q", "main"]);
    git(&root, &["merge", "-q", "--no-ff", "--no-commit", "side"]);
    let asset = db.create_asset(Some(&id), "icon.svg", "image/svg+xml", b"icon").expect("asset");
    insert(&db, &id, picture(&asset));
    sync(&db);
    commit(&root, "Merge");
    fs::remove_file(image_file(&root.join("designs/home"), b"icon")).expect("remove");
    commit(&root, "Lose the file");
    assert_eq!(files(&fresh(&root), &id).error, None);
}

#[test]
fn an_image_replaced_in_version_1_never_lands_in_another_design() {
    let (_tmp, root, db) = setup();
    repository(&root);
    let photo = b"old photo".as_slice();
    let mut made = Vec::new();
    for (name, uses) in [("Alpha", 2), ("Beta", 1)] {
        let id = db.create_in_project(name, Some(&root)).expect("create").id;
        let mut images: Vec<_> = (0..uses).map(|_| db.create_asset(Some(&id), "a.png", "image/png", photo).expect("asset")).collect();
        images.sort();
        images.iter().for_each(|asset| insert(&db, &id, picture(asset)));
        sync(&db);
        let dir = root.join("designs").join(name.to_lowercase());
        as_version_1(&dir);
        made.push((id, images, dir));
    }
    commit(&root, "Version 1");
    git(&root, &["switch", "-qc", "old"]);
    replace_image(&made[0].2, &made[0].1[1], b"another photo");
    commit(&root, "Replace");
    git(&root, &["switch", "-q", "main"]);
    sync(&db);
    db.upgrade_project(&root).expect("upgrade");
    commit(&root, "Upgrade");
    // Git takes the upgrade for renames, and gives the new bytes to a file that had the old ones.
    git(&root, &["merge", "-q", "--no-edit", "old"]);
    sync(&db);
    assert_eq!(db.asset_bytes(&made[1].1[0]).expect("read").expect("asset").1, photo);
    assert!(made.iter().any(|(id, ..)| files(&db, id).error.is_some_and(|e| e.contains("not the image its name says"))));
}

#[test]
fn an_upgrade_that_stopped_before_the_header_leaves_no_new_images() {
    let (_tmp, root, db) = setup();
    let (id, _, dir) = pictures(&db, &root, &[b"icon", b"photo"]);
    let new = on_disk(&dir);
    as_version_1(&dir);
    sync(&db);
    let old = on_disk(&dir);
    // The images are written first.
    for frames in [false, true] {
        let mut link = db.link(&id, true).expect("read").expect("link");
        link.pending = Some(new.iter().map(|(path, bytes)| (path.clone(), digest(bytes))).collect());
        db.save_link(&link).expect("save");
        for (path, bytes) in new.iter().filter(|(path, _)| path.starts_with("assets/") || (frames && path.starts_with("frames/"))) {
            fs::write(dir.join(path), bytes).expect("write");
        }
        sync(&db);
        assert_eq!((files(&db, &id).error, on_disk(&dir), image_names(&dir).len()), (None, old.clone(), 2));
    }
}

#[test]
fn an_upgrade_writes_nothing_when_a_design_never_loaded() {
    let (_tmp, root, db) = setup();
    design(&db, &root, "Home");
    let dir = root.join("designs/home");
    as_version_1(&dir);
    let broken = root.join("designs/broken");
    fs::create_dir_all(&broken).expect("folder");
    fs::write(broken.join("document.json"), "{\n  \"id\": \"design_x\"\n}\n").expect("header");
    assert!(db.upgrade_project(&root).expect_err("broken").to_string().contains("designs/broken is not in sync"));
    assert_eq!(header(&dir)["format"], 1);

    // The library can know the design from before.
    fs::remove_dir_all(&broken).expect("remove");
    design(&db, &root, "Other");
    db.close_project(&root).expect("close");
    edit(&root.join("designs/other/styles.json"), "{}", "{");
    db.open_project(&root).expect("open");
    assert!(db.upgrade_project(&root).expect_err("unreadable").to_string().contains("designs/other is not in sync"));
    assert_eq!(header(&dir)["format"], 1);
}

#[test]
fn line_endings_do_not_part_designs_that_share_an_svg() {
    let (_tmp, root, db) = setup();
    repository(&root);
    let (id, assets, dir) = pictures(&db, &root, &[b"<svg>\r\n</svg>\r\n"]);
    let twin = db.duplicate(&id).expect("duplicate").id;
    sync(&db);
    commit(&root, "Add");
    let revisions = || [&id, &twin].map(|id| db.revision(id).expect("revision").expect("design"));
    let before = revisions();
    let head = crate::repository::history::resolved_head(&root).expect("head").expect("commit");
    db.restore_commit(&id, &head, before[0], Some("main")).expect("restore");
    as_version_1(&dir);
    edit(&dir.join(format!("assets/root-{}", assets[0])), "\n", "\r\n");
    sync(&db);
    assert_eq!((revisions(), files(&db, &id).error, files(&db, &twin).error), (before, None, None));
    assert_eq!(db.list(Listing::Active).expect("designs").len(), 2);
}

#[test]
fn a_lost_image_is_found_in_a_commit_that_is_on_no_branch() {
    let (_tmp, root, db) = setup();
    repository(&root);
    git(&root, &["commit", "-q", "--allow-empty", "-m", "Start"]);
    git(&root, &["switch", "-q", "--detach"]);
    let (_, assets, dir) = pictures(&db, &root, &[b"icon"]);
    commit(&root, "Add");
    fs::remove_file(image_file(&dir, b"icon")).expect("remove");
    commit(&root, "Lose the file");
    let head = crate::repository::history::resolved_head(&root).expect("head").expect("commit");
    git(&root, &["switch", "-q", "main"]);
    let design = crate::repository::revisions::read(&root, &head, "designs/home").expect("read").expect("design");
    assert_eq!(design.assets[&assets[0]].1[..], *b"icon");
}

#[test]
fn an_order_with_every_digit_comes_back_as_it_was() {
    let (_tmp, root, db) = setup();
    let id = db.create_in_project("Home", Some(&root)).expect("create").id;
    let mut node = frame("Home");
    if let Node::Element(n) = &mut node {
        n.order = 1.5999999999999999;
    }
    insert(&db, &id, node);
    sync(&db);
    let orders = |db: &Db| db.get(&id).expect("design").document.nodes.values().map(Node::order).collect::<Vec<_>>();
    assert_eq!(orders(&fresh(&root)), [1.5999999999999999]);
}

#[test]
fn an_upgrade_waits_for_images_that_git_lfs_has_not_fetched() {
    let (_tmp, root, db) = setup();
    let (_, assets, dir) = pictures(&db, &root, &[b"icon"]);
    as_version_1(&dir);
    let file = dir.join(format!("assets/root-{}", assets[0]));
    fs::write(&file, "version https://git-lfs.github.com/spec/v1\n").expect("pointer");
    let clone = fresh(&root);
    assert!(clone.upgrade_project(&root).expect_err("not fetched").to_string().contains("git lfs pull"));
    assert_eq!(header(&dir)["format"], 1);
    fs::write(&file, "icon").expect("fetch");
    assert_eq!(clone.upgrade_project(&root).expect("upgrade"), ["home"]);
}
