use std::fs;
use std::path::PathBuf;

use sheet_model::{Component, Node, Operation, Transaction, ops::NodePatch, relink::LayerIndex};

use super::super::projects::Scope;
use super::super::tests::{as_version_1, commit, fixture, frame, git, insert, replace_image};
use super::*;

fn style(db: &Db, id: &str, property: &str, value: &str) {
    let (summary, doc) = db.current_design(id).expect("design");
    let styles = [(property.to_owned(), Some(value.to_owned()))].into();
    let patch = NodePatch::Element { tag: None, attributes: Default::default(), styles };
    let node = doc.roots[0].clone();
    db.apply(id, summary.revision, &Transaction::new("Style", vec![Operation::NodePatch { id: node, patch }]), "test").expect("style");
}

fn sync(db: &Db) {
    db.sync_projects(Scope::Everything).expect("sync");
}

fn styled(db: &Db, id: &str, property: &str) -> Option<String> {
    let doc = db.current_design(id).expect("design").1;
    doc.nodes.values().find_map(|n| match n {
        Node::Element(e) => e.styles.get(property).map(ToString::to_string),
        _ => None,
    })
}

fn fails(root: &Path, args: &[&str]) {
    let output = std::process::Command::new("git").current_dir(root).args(args).output().expect("git");
    assert!(!output.status.success(), "Git reports a conflict");
}

fn error_of(db: &Db, id: &str) -> Option<String> {
    db.design_files(id).expect("files").expect("linked").error
}

/// `main` and `try` each change the first frame's colour, its name and one more thing.
fn diverged() -> (tempfile::TempDir, PathBuf, Db, String) {
    let (tmp, root, db, id) = fixture();
    git(&root, &["switch", "-qc", "try"]);
    style(&db, &id, "color", "red");
    style(&db, &id, "opacity", "0.5");
    db.rename(&id, "Payment").expect("rename");
    let asset = db.create_asset(Some(&id), "new.png", "image/png", b"theirs").expect("asset");
    let mut node = frame("Theirs");
    if let Node::Element(n) = &mut node {
        n.styles.insert("background-image".into(), format!("url(asset:{asset})"));
    }
    insert(&db, &id, node);
    sync(&db);
    commit(&root, "Try red");
    db.switch_branch(&root, "main").expect("switch");
    style(&db, &id, "color", "blue");
    style(&db, &id, "z-index", "3");
    db.rename(&id, "Checkout page").expect("rename");
    sync(&db);
    commit(&root, "Go blue");
    (tmp, root, db, id)
}

#[test]
fn a_merge_keeps_both_sides_and_asks_only_about_the_rest() {
    for (keep, colour) in [(0, "blue"), (1, "red")] {
        let (_tmp, root, db, id) = fixture();
        git(&root, &["switch", "-qc", "try"]);
        style(&db, &id, "color", "red");
        style(&db, &id, "opacity", "0.5");
        insert(&db, &id, frame("Theirs"));
        sync(&db);
        commit(&root, "Try red");
        db.switch_branch(&root, "main").expect("switch");
        style(&db, &id, "color", "blue");
        style(&db, &id, "z-index", "3");
        sync(&db);
        commit(&root, "Go blue");

        fails(&root, &["merge", "-q", "try"]);
        sync(&db);
        assert!(db.design_files(&id).expect("files").expect("linked").conflicted(), "{:?}", error_of(&db, &id));
        let conflict = db.conflict(&id).expect("conflict");
        assert_eq!((conflict.names.clone(), conflict.settled), (["main".into(), "try".into()], false));
        db.resolve_conflict(&id, &conflict, keep).expect("resolve");

        sync(&db);
        assert_eq!(error_of(&db, &id), None);
        assert_eq!(styled(&db, &id, "color").as_deref(), Some(colour));
        assert_eq!((styled(&db, &id, "opacity").as_deref(), styled(&db, &id, "z-index").as_deref()), (Some("0.5"), Some("3")));
        assert_eq!(db.current_design(&id).expect("design").1.roots.len(), 2);
        let again = db.resolve_conflict(&id, &conflict, keep).expect_err("resolved").to_string();
        assert!(again.contains("no conflicts any more"), "{again}");
        commit(&root, "Merge try");
        assert!(db.resolve_conflict(&id, &conflict, keep).is_err(), "the merge is over");
        assert_eq!(db.design_heads(crate::Listing::Active).expect("list").len(), 1, "no copy without unsaved edits");
    }
}

/// An outcome that does not hold together is one side as a whole, so each has to have both sides' edits.
#[test]
fn both_outcomes_have_the_links_and_layers_that_each_side_made() {
    for (keep, component) in [(0, "ours"), (1, "theirs")] {
        let (_tmp, root, db, id) = fixture();
        let edit = |plan: &dyn Fn(&Document) -> Vec<Operation>| {
            let (summary, doc) = db.current_design(&id).expect("design");
            db.apply(&id, summary.revision, &Transaction::new("Edit", plan(&doc)), "test").expect("edit");
        };
        let link = |doc: &Document, layer: &str, to: &str| LayerIndex::new(doc).plan(doc, layer, to).expect("a link");
        // After the first frame, which is the one that `style` edits.
        let [card, note, row] = [("Card", 2.), ("Note", 3.), ("Row", 4.)].map(|(name, order)| {
            let mut node = frame(name);
            if let Node::Element(layer) = &mut node { layer.order = order; }
            node
        });
        let [card_id, note_id, row_id] = [&card, &note, &row].map(|node| node.id().to_owned());
        edit(&|_| {
            let layers = [&card, &note, &row].map(|node| Operation::NodeInsert { node: node.clone() });
            layers.into_iter().chain(["ours", "theirs"].map(|name| {
                let template = frame(name);
                let component = Component { id: name.into(), name: name.into(), template_root_ids: vec![template.id().to_owned()], stylesheet_id: None, description: None, props: Vec::new(), program: None };
                Operation::ComponentDefine { component, template: vec![template], stylesheet: None }
            })).collect()
        });
        sync(&db);
        commit(&root, "Layers");
        git(&root, &["switch", "-qc", "try"]);
        style(&db, &id, "color", "red");
        style(&db, &id, "opacity", "0.5");
        edit(&|doc| vec![link(doc, &row_id, "theirs"), Operation::NodeMove { id: note_id.clone(), parent_id: Some(card_id.clone()), order: 1. }]);
        sync(&db);
        commit(&root, "Try red");
        db.switch_branch(&root, "main").expect("switch");
        style(&db, &id, "color", "blue");
        style(&db, &id, "z-index", "3");
        edit(&|doc| vec![link(doc, &row_id, "ours"), Operation::NodeDelete { id: card_id.clone() }]);
        sync(&db);
        commit(&root, "Go blue");

        fails(&root, &["merge", "-q", "try"]);
        sync(&db);
        let conflict = db.conflict(&id).expect("conflict");
        assert!(!conflict.settled);
        db.resolve_conflict(&id, &conflict, keep).expect("resolve");
        sync(&db);
        assert_eq!(error_of(&db, &id), None);
        assert_eq!((styled(&db, &id, "opacity").as_deref(), styled(&db, &id, "z-index").as_deref()), (Some("0.5"), Some("3")));
        let doc = db.current_design(&id).expect("design").1;
        let linked: Vec<_> = doc.instances.values().map(|link| (link.root_id.as_str(), link.component_id.as_str())).collect();
        assert_eq!(linked, [(row_id.as_str(), component)]);
        let frame = (keep == 1).then_some(card_id.as_str());
        assert_eq!((doc.nodes.contains_key(&card_id), doc.nodes[&note_id].parent_id()), (keep == 1, frame));
    }
}

#[test]
fn renames_and_images_from_both_sides_survive_a_conflicted_header() {
    let (_tmp, root, db, id) = diverged();
    fails(&root, &["merge", "-q", "try"]);
    sync(&db);
    let conflict = db.conflict(&id).unwrap_or_else(|e| panic!("{e}: {:?}", db.design_files(&id)));
    db.resolve_conflict(&id, &conflict, 1).expect("resolve");
    sync(&db);
    let files = db.design_files(&id).expect("files").expect("linked");
    assert_eq!((files.error.clone(), files.missing), (None, false));
    let (summary, doc) = db.current_design(&id).expect("design");
    assert_eq!((summary.name.as_str(), doc.roots.len()), ("Payment", 2));
    for asset in sheet_model::assets::references(&doc) {
        assert!(db.asset_bytes(&asset).expect("asset").is_some());
    }
    let dir = files.path().expect("folder");
    let header = fs::read_to_string(dir.join("document.json")).expect("header");
    assert!(header.contains("Payment") && !header.contains("<<<<<<<"));
    assert_eq!(fs::read_dir(root.join("designs")).expect("designs").count(), 1, "the other name's folder is gone");
    assert_eq!(fs::read_dir(dir.join("assets")).expect("assets").count(), 2);
}

#[test]
fn a_rebase_conflict_names_the_commit_and_keeps_edits_made_meanwhile() {
    let (_tmp, root, db, id) = fixture();
    git(&root, &["switch", "-qc", "try"]);
    style(&db, &id, "color", "red");
    sync(&db);
    commit(&root, "Try red");
    style(&db, &id, "opacity", "0.5");
    sync(&db);
    commit(&root, "Fade");
    db.switch_branch(&root, "main").expect("switch");
    style(&db, &id, "color", "blue");
    sync(&db);
    commit(&root, "Go blue");
    db.switch_branch(&root, "try").expect("switch");
    fails(&root, &["rebase", "-q", "main"]);
    sync(&db);
    insert(&db, &id, frame("Meanwhile"));
    let conflict = db.conflict(&id).expect("conflict");
    assert_eq!(conflict.names, ["main", "Try red"]);
    db.resolve_conflict(&id, &conflict, 1).expect("resolve");
    assert_eq!(styled(&db, &id, "color").as_deref(), Some("red"));
    let names: Vec<_> = db.design_heads(crate::Listing::Active).expect("list").into_iter().map(|d| d.name).collect();
    assert!(names.contains(&"Checkout (unsaved edits)".into()), "{names:?}");
}

#[test]
fn a_project_opened_mid_merge_shows_our_side_and_can_be_resolved() {
    let (_tmp, root, _db, id) = diverged();
    fails(&root, &["merge", "-q", "try"]);
    let db = Db::in_memory().expect("db");
    db.open_project(&root).expect("open");
    assert!(db.design_files(&id).expect("files").expect("listed").conflicted());
    let (summary, _) = db.current_design(&id).expect("design");
    assert_eq!((summary.name.as_str(), styled(&db, &id, "color").as_deref()), ("Checkout page", Some("blue")));
    let conflict = db.conflict(&id).expect("conflict");
    db.resolve_conflict(&id, &conflict, 0).expect("resolve");
    sync(&db);
    assert_eq!((error_of(&db, &id), styled(&db, &id, "opacity").as_deref()), (None, Some("0.5")));
    for asset in sheet_model::assets::references(&db.current_design(&id).expect("design").1) {
        assert!(db.asset_bytes(&asset).expect("asset").is_some());
    }
}

/// A conflicted merge of what `theirs` and `ours` do to a design with one image, whose ID they get.
fn merged(old: bool, theirs: impl Fn(&Db, &str, &str, &Path), ours: impl Fn(&Db, &str, &str, &Path)) -> (tempfile::TempDir, PathBuf, Db, String, String) {
    let (tmp, root, db, id) = fixture();
    let dir = root.join("designs/checkout");
    if old {
        as_version_1(&dir);
        sync(&db);
        commit(&root, "Version 1");
    }
    let asset = sheet_model::assets::references(&db.get(&id).expect("design").document).into_iter().next().expect("image").into_owned();
    git(&root, &["switch", "-qc", "try"]);
    theirs(&db, &id, &asset, &dir);
    sync(&db);
    commit(&root, "Theirs");
    db.switch_branch(&root, "main").expect("switch");
    ours(&db, &id, &asset, &dir);
    sync(&db);
    commit(&root, "Ours");
    fails(&root, &["merge", "-q", "try"]);
    sync(&db);
    (tmp, root, db, id, asset)
}

fn add_image(db: &Db, id: &str) {
    let asset = db.create_asset(Some(id), "new.png", "image/png", id.as_bytes()).expect("asset");
    let mut node = frame("New");
    if let Node::Element(n) = &mut node {
        n.styles.insert("background-image".into(), format!("url(asset:{asset})"));
    }
    insert(db, id, node);
}

#[test]
fn an_image_that_one_side_replaced_stays_replaced() {
    for old in [false, true] {
        let replace = |db: &Db, id: &str, asset: &str, dir: &Path| {
            replace_image(dir, asset, b"theirs");
            sync(db);
            add_image(db, id);
        };
        let (_tmp, _root, db, id, asset) = merged(old, replace, |db, id, _, _| add_image(db, id));
        let conflict = db.conflict(&id).expect("conflict");
        assert!(conflict.settled);
        db.resolve_conflict(&id, &conflict, 0).expect("resolve");
        sync(&db);
        assert_eq!(error_of(&db, &id), None);
        assert_eq!(db.asset_bytes(&asset).expect("read").expect("asset").1, b"theirs");
    }
}

#[test]
fn an_image_that_both_sides_replaced_is_a_choice() {
    for (keep, bytes) in [b"ours".as_slice(), b"theirs"].into_iter().enumerate() {
        let (_tmp, root, db, id, asset) = merged(false, |_, _, asset, dir| replace_image(dir, asset, b"theirs"), |_, _, asset, dir| replace_image(dir, asset, b"ours"));
        let conflict = db.conflict(&id).expect("conflict");
        assert!(!conflict.settled);
        db.resolve_conflict(&id, &conflict, keep).expect("resolve");
        sync(&db);
        assert_eq!(db.asset_bytes(&asset).expect("read").expect("asset").1, bytes);
        assert_eq!(fs::read_dir(root.join("designs/checkout/assets")).expect("assets").count(), 1, "the other image's file goes");
    }
}

#[test]
fn resolving_leaves_a_file_that_neither_side_lists() {
    let (_tmp, root, db, id, asset) = merged(false, |db, id, _, _| style(db, id, "color", "red"), |db, id, _, _| style(db, id, "color", "blue"));
    // Where version 1 would have the image.
    let mine = root.join(format!("designs/checkout/assets/root-{asset}"));
    fs::write(&mine, "mine").expect("write");
    let conflict = db.conflict(&id).expect("conflict");
    db.resolve_conflict(&id, &conflict, 0).expect("resolve");
    sync(&db);
    assert_eq!((error_of(&db, &id), fs::read_to_string(&mine).expect("file")), (None, "mine".into()));
}

#[test]
fn resolving_after_two_renames_leaves_a_file_named_like_the_other_sides_image() {
    let (_tmp, root, db, id) = diverged();
    let mine = root.join(format!("designs/checkout-page/assets/sha256-{}", snapshot::digest(b"theirs")));
    fs::write(&mine, "mine").expect("write");
    fails(&root, &["merge", "-q", "try"]);
    sync(&db);
    let conflict = db.conflict(&id).expect("conflict");
    assert!(db.resolve_conflict(&id, &conflict, 0).expect_err("the name is taken").to_string().contains("Move it out"));
    assert_eq!(fs::read_to_string(&mine).expect("file"), "mine");
    fs::remove_file(&mine).expect("move");
    db.resolve_conflict(&id, &db.conflict(&id).expect("conflict"), 0).expect("resolve");
    sync(&db);
    assert_eq!(error_of(&db, &id), None);
}

#[test]
fn resolving_after_one_rename_leaves_no_image_of_the_other_side() {
    for (keep, bytes) in [b"ours".as_slice(), b"theirs"].into_iter().enumerate() {
        let theirs = |db: &Db, id: &str, asset: &str, dir: &Path| {
            replace_image(dir, asset, b"theirs");
            sync(db);
            style(db, id, "color", "red");
        };
        let ours = |db: &Db, id: &str, asset: &str, dir: &Path| {
            replace_image(dir, asset, b"ours");
            sync(db);
            style(db, id, "color", "blue");
            db.rename(id, "Payment").expect("rename");
        };
        let (_tmp, root, db, id, _) = merged(false, theirs, ours);
        db.resolve_conflict(&id, &db.conflict(&id).expect("conflict"), keep).expect("resolve");
        sync(&db);
        let left: Vec<_> = fs::read_dir(root.join("designs/payment/assets")).expect("assets").map(|e| fs::read(e.expect("entry").path()).expect("image")).collect();
        assert_eq!((error_of(&db, &id), left), (None, vec![bytes.to_vec()]));
    }
}

#[cfg(unix)]
#[test]
fn resolving_touches_nothing_behind_a_linked_folder() {
    let (_tmp, root, db, id, _) = merged(false, |_, _, asset, dir| replace_image(dir, asset, b"theirs"), |_, _, asset, dir| replace_image(dir, asset, b"ours"));
    let (assets, shared) = (root.join("designs/checkout/assets"), root.join("shared"));
    fs::rename(&assets, &shared).expect("move");
    std::os::unix::fs::symlink(&shared, &assets).expect("link");
    db.resolve_conflict(&id, &db.conflict(&id).expect("conflict"), 0).expect_err("a linked folder");
    assert_eq!(fs::read_dir(&shared).expect("shared").count(), 2);
}

#[cfg(unix)]
#[test]
fn resolving_leaves_a_linked_design_folder_alone() {
    let (_tmp, root, db, id) = diverged();
    fails(&root, &["merge", "-q", "try"]);
    sync(&db);
    let conflict = db.conflict(&id).expect("conflict");
    let kept = db.design_files(&id).expect("files").expect("linked").folder.expect("folder");
    let other = root.join("designs").join(if kept == "payment" { "checkout-page" } else { "payment" });
    fs::rename(&other, root.join("elsewhere")).expect("move");
    std::os::unix::fs::symlink(root.join("elsewhere"), &other).expect("link");
    let files = || fs::read_dir(root.join("elsewhere/assets")).expect("assets").count();
    let before = files();
    db.resolve_conflict(&id, &conflict, 0).expect("resolve");
    assert_eq!(files(), before);
}

#[test]
fn a_pointer_from_git_lfs_is_not_named_as_an_image() {
    let theirs = |db: &Db, id: &str, asset: &str, dir: &Path| {
        replace_image(dir, asset, b"version https://git-lfs.github.com/spec/v1\n");
        sync(db);
        style(db, id, "color", "red");
    };
    let ours = |db: &Db, id: &str, _: &str, dir: &Path| {
        db.upgrade_project(dir.ancestors().nth(2).expect("root")).expect("upgrade");
        style(db, id, "color", "blue");
    };
    let (_tmp, _root, db, id, _) = merged(true, theirs, ours);
    let before = db.revision(&id).expect("revision");
    assert!(db.resolve_conflict(&id, &db.conflict(&id).expect("conflict"), 0).expect_err("a pointer").to_string().contains("Git LFS"));
    assert_eq!(db.revision(&id).expect("revision"), before);
}

#[test]
fn a_pointer_from_git_lfs_that_no_outcome_uses_does_not_stop_resolving() {
    for (keep, colour) in [(0, "blue"), (1, "red")] {
        let (_tmp, root, db, id) = fixture();
        let dir = root.join("designs/checkout");
        as_version_1(&dir);
        let asset = sheet_model::assets::references(&db.get(&id).expect("design").document).into_iter().next().expect("image").into_owned();
        replace_image(&dir, &asset, b"version https://git-lfs.github.com/spec/v1\n");
        sync(&db);
        commit(&root, "Version 1");
        git(&root, &["switch", "-qc", "try"]);
        style(&db, &id, "color", "red");
        sync(&db);
        commit(&root, "Theirs");
        db.switch_branch(&root, "main").expect("switch");
        let (summary, doc) = db.current_design(&id).expect("design");
        let patch = NodePatch::Element { tag: None, attributes: Default::default(), styles: [("background-image".into(), None)].into() };
        db.apply(&id, summary.revision, &Transaction::new("Drop", vec![Operation::NodePatch { id: doc.roots[0].clone(), patch }]), "test").expect("drop");
        sync(&db);
        db.upgrade_project(&root).expect("upgrade");
        style(&db, &id, "color", "blue");
        sync(&db);
        commit(&root, "Ours");
        fails(&root, &["merge", "-q", "try"]);
        sync(&db);
        db.resolve_conflict(&id, &db.conflict(&id).expect("conflict"), keep).expect("resolve");
        sync(&db);
        assert_eq!((error_of(&db, &id), styled(&db, &id, "color").as_deref()), (None, Some(colour)));
    }
}
