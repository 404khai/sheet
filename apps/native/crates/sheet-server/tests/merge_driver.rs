//! `sheet git merge-driver`, run by Git in real repositories.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};
use sheet_db::{Db, repository::projects::Scope};
use sheet_model::{Document, Transaction};

/// The file of the frame that every case edits.
const FRAME: &str = "designs/checkout/frames/root-frame.json";

struct Repo {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    id: String,
}

fn git(root: &Path, args: &[&str]) -> Output {
    Command::new("git").current_dir(root).args(args).env("GIT_EDITOR", "true").env("LC_ALL", "C").output().expect("start git")
}

fn done(output: &Output) {
    assert!(output.status.success(), "{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
}

fn layer(id: &str, parent: Option<&str>, order: f64) -> Value {
    json!({ "type": "node.insert", "node": { "kind": "element", "id": id, "parentId": parent, "order": order, "namespace": "html", "tag": "div",
        "styles": { "left": "0px", "top": "0px", "width": "10px", "height": "10px", "margin-left": "4px", "margin": "0", "color": "red" } } })
}

fn style(id: &str, name: &str, value: &str) -> Value {
    json!({ "type": "node.patch", "id": id, "patch": { "kind": "element", "styles": { name: value } } })
}

fn delete(id: &str) -> Value {
    json!({ "type": "node.delete", "id": id })
}

fn place(id: &str, parent: &str, order: f64) -> Value {
    json!({ "type": "node.move", "id": id, "parentId": parent, "order": order })
}

fn image(repo: &Repo, layer: &str, bytes: &[u8]) -> Value {
    let asset = repo.db.create_asset(Some(&repo.id), "test.png", "image/png", bytes).expect("asset");
    style(layer, "background-image", &format!("url(asset:{asset})"))
}

impl Repo {
    /// `frame` holds `a`, `b` with `inner` in it, and `c`. `other` is a frame of its own.
    fn new() -> Repo {
        let tmp = tempfile::tempdir().expect("worktree");
        let root = tmp.path().canonicalize().expect("path");
        done(&git(&root, &["init", "-q", "-b", "main"]));
        let driver = format!("'{}' git merge-driver %O %A %B %P", env!("CARGO_BIN_EXE_sheet-mcp").replace('\\', "/"));
        for (key, value) in [
            ("user.name", "Sheet Test"), ("user.email", "sheet@example.test"), ("commit.gpgsign", "false"), ("core.hooksPath", ".git/no-hooks"),
            ("core.autocrlf", "false"), ("merge.conflictStyle", "merge"), ("merge.sheet.driver", &driver),
        ] {
            done(&git(&root, &["config", key, value]));
        }
        fs::write(root.join(".gitattributes"), "designs/*/*.json merge=sheet\ndesigns/*/frames/*.json merge=sheet\n").expect("attributes");
        let db = Db::in_memory().expect("db");
        db.open_project(&root).expect("open");
        let id = db.create_in_project("Checkout", Some(&root)).expect("design").id;
        let repo = Repo { _tmp: tmp, root, db, id };
        repo.edit(json!([
            layer("frame", None, 1.), layer("a", Some("frame"), 1.), layer("b", Some("frame"), 2.), layer("inner", Some("b"), 1.), layer("c", Some("frame"), 3.),
            layer("other", None, 2.),
            { "type": "stylesheet.insert", "stylesheet": { "id": "sheet", "name": "Sheet", "order": 1, "rules": {} } },
            { "type": "rule.insert", "stylesheetId": "sheet", "rule": { "id": "rule", "selector": ".card", "order": 1, "declarations": { "margin-left": "4px", "margin": "0", "color": "red" } } },
        ]));
        repo.commit("Add checkout");
        repo
    }

    fn doc(&self) -> std::sync::Arc<Document> {
        self.db.current_design(&self.id).expect("design").1
    }

    fn sync(&self) {
        self.db.sync_projects(Scope::Everything).expect("sync");
    }

    fn edit(&self, operations: Value) {
        let revision = self.db.revision(&self.id).expect("revision").expect("design");
        let edit = Transaction::new("Edit", serde_json::from_value(operations).expect("operations"));
        self.db.apply(&self.id, revision, &edit, "test").expect("edit");
    }

    fn commit(&self, message: &str) {
        self.sync();
        done(&git(&self.root, &["add", "-A"]));
        done(&git(&self.root, &["commit", "-qm", message]));
    }

    fn switch(&self, args: &[&str]) {
        done(&git(&self.root, &[&["switch", "-q"], args].concat()));
        self.sync();
    }

    /// Commits `theirs` on the branch `try` and `ours` on `main`, which stays checked out.
    fn diverge(&self, ours: impl FnOnce(), theirs: impl FnOnce()) {
        self.switch(&["-c", "try"]);
        theirs();
        self.commit("Theirs");
        self.switch(&["main"]);
        ours();
        self.commit("Ours");
    }

    fn file(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).expect("file")
    }

    fn style(&self, layer: &str, name: &str) -> Option<String> {
        self.doc().element(layer)?.styles.get(name).cloned()
    }

    fn images(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.root.join("designs/checkout/assets")).into_iter().flatten().map(|entry| entry.expect("image").file_name().into_string().expect("name")).collect();
        names.sort();
        names
    }

    /// Rewrites the files as a Sheet that only knows version 1 does.
    fn as_version_1(&self) {
        let dir = self.root.join("designs/checkout");
        let header = fs::read_to_string(dir.join("document.json")).expect("header");
        let mut old = header.replace("\"format\": 2", "\"format\": 1");
        for (id, entry) in serde_json::from_str::<Value>(&header).expect("json")["assets"].as_object().expect("images") {
            let (media, digest) = entry.as_str().and_then(|entry| entry.split_once(";sha256=")).expect("entry");
            fs::copy(dir.join(format!("assets/sha256-{digest}")), dir.join(format!("assets/root-{id}"))).expect("image");
            old = old.replace(&format!("\"{id}\": {entry}"), &format!("\"{id}\": \"{media}\""));
        }
        for name in self.images().iter().filter(|name| name.starts_with("sha256-")) {
            fs::remove_file(dir.join("assets").join(name)).expect("image");
        }
        fs::write(dir.join("document.json"), old).expect("header");
        for file in fs::read_dir(dir.join("frames")).expect("frames") {
            let path = file.expect("frame").path();
            let (mut id, mut text) = (String::new(), String::new());
            for line in fs::read_to_string(&path).expect("frame").lines() {
                if let Some(key) = line.strip_prefix("  \"").and_then(|line| line.strip_suffix("\": {")) { id = key.into(); }
                text += &format!("{line}\n");
                if line.starts_with("    \"kind\"") { text += &format!("    \"id\": \"{id}\",\n"); }
            }
            fs::write(path, text).expect("frame");
        }
    }

    fn upgrade(&self) {
        assert_eq!(self.db.upgrade_project(&self.root).expect("upgrade"), ["checkout"]);
    }

    /// Sheet reads the merged files, and writing the design again changes none of them.
    fn settled(&self) {
        self.sync();
        let files = self.db.design_files(&self.id).expect("files").expect("linked");
        assert_eq!((files.error, files.missing), (None, false));
        assert_eq!(String::from_utf8_lossy(&git(&self.root, &["status", "--porcelain"]).stdout), "", "the merge is committed");
        let was = self.style("other", "color").expect("color");
        for color in ["black", &was] {
            self.edit(json!([style("other", "color", color)]));
            self.sync();
        }
        assert_eq!(String::from_utf8_lossy(&git(&self.root, &["diff"]).stdout), "", "Sheet writes the same bytes");
    }

    /// Git asks a person, Sheet shows that, and Resolve… finishes it with the side at `keep`.
    fn resolve(&self, keep: usize) {
        self.sync();
        assert!(self.db.design_files(&self.id).expect("files").expect("linked").conflicted(), "{}", self.file(FRAME));
        let conflict = self.db.conflict(&self.id).expect("conflict");
        self.db.resolve_conflict(&self.id, &conflict, keep).expect("resolve");
        self.sync();
        assert_eq!(self.db.design_files(&self.id).expect("files").expect("linked").error, None);
        self.commit("Merge try");
        self.settled();
    }
}

#[test]
fn changes_that_do_not_touch_each_other_merge_and_leave_sheets_own_bytes() {
    let card = |id: &str, order: f64| layer(id, Some("frame"), order);
    let rule = |id: &str, order: f64| json!({ "type": "rule.insert", "stylesheetId": "sheet", "rule": { "id": id, "selector": id, "order": order, "declarations": { "color": "red" } } });
    let declare = |name: &str, value: &str| json!({ "type": "rule.patch", "stylesheetId": "sheet", "id": "rule", "patch": { "declarations": { name: value } } });
    type Check = fn(&Repo) -> bool;
    let cases: [(&str, Value, Value, Check); 9] = [
        ("neighbouring properties", json!([style("a", "left", "1px")]), json!([style("a", "top", "2px")]), |r| r.style("a", "left").as_deref() == Some("1px") && r.style("a", "top").as_deref() == Some("2px")),
        ("distant properties", json!([style("a", "left", "1px")]), json!([style("a", "color", "blue")]), |r| r.style("a", "left").as_deref() == Some("1px") && r.style("a", "color").as_deref() == Some("blue")),
        ("neighbouring layers", json!([style("a", "color", "blue")]), json!([style("b", "left", "2px")]), |r| r.style("a", "color").as_deref() == Some("blue") && r.style("b", "left").as_deref() == Some("2px")),
        ("two new layers in one place", json!([card("d", 4.)]), json!([card("e", 5.)]), |r| r.doc().index().children("frame") == ["a", "b", "c", "d", "e"]),
        ("a reorder and an edit", json!([place("a", "frame", 9.)]), json!([style("a", "left", "2px")]), |r| r.doc().index().children("frame") == ["b", "c", "a"] && r.style("a", "left").as_deref() == Some("2px")),
        ("a deletion and an edit elsewhere", json!([delete("b")]), json!([style("a", "left", "2px"), style("c", "left", "2px")]), |r| r.doc().index().children("frame") == ["a", "c"] && r.doc().element("inner").is_none()),
        ("two new properties", json!([style("a", "opacity", "0.5")]), json!([style("a", "z-index", "3")]), |r| {
            r.doc().element("a").expect("a").styles.keys().map(|name| name.as_str()).collect::<Vec<_>>().join(" ") == "left top width height margin-left margin color opacity z-index"
        }),
        ("two new rules", json!([rule("d", 2.)]), json!([rule("e", 3.)]), |r| r.doc().stylesheets["sheet"].rule_order == ["rule", "d", "e"]),
        ("declarations of one rule", json!([declare("margin-left", "8px")]), json!([declare("margin", "1px")]), |r| {
            r.doc().stylesheets["sheet"].rules["rule"].declarations.iter().map(|(name, value)| format!("{name}:{value}")).collect::<Vec<_>>().join(" ") == "color:red margin-left:8px margin:1px"
        }),
    ];
    for (what, ours, theirs, holds) in cases {
        let repo = Repo::new();
        repo.diverge(|| repo.edit(ours), || repo.edit(theirs));
        let merge = git(&repo.root, &["merge", "-q", "--no-edit", "try"]);
        assert!(merge.status.success(), "{what}: {}{}", String::from_utf8_lossy(&merge.stderr), repo.file(FRAME));
        repo.settled();
        assert!(holds(&repo), "{what}: {}", repo.file(FRAME));
    }
}

#[test]
fn a_real_choice_stays_a_conflict_that_resolve_can_finish() {
    let new = || json!([layer("new", Some("b"), 2.)]);
    type Check = fn(&Repo) -> bool;
    let cases: [(&str, Value, Value, usize, Check); 5] = [
        ("one property", json!([style("a", "left", "1px"), style("c", "top", "1px")]), json!([style("a", "left", "2px"), style("c", "left", "2px")]), 1, |r| {
            [("a", "left"), ("c", "top"), ("c", "left")].map(|(id, name)| r.style(id, name).unwrap_or_default()) == ["2px", "1px", "2px"]
        }),
        ("a deletion and an edit", json!([delete("b")]), json!([style("inner", "left", "2px")]), 1, |r| r.style("inner", "left").as_deref() == Some("2px")),
        ("an edit and a deletion", json!([style("inner", "left", "2px")]), json!([delete("b")]), 1, |r| r.doc().element("b").is_none()),
        ("a layer added to one the branch deleted", new(), json!([delete("b")]), 0, |r| r.doc().element("b").is_none()),
        ("a layer edited in a frame and moved out of it", json!([style("a", "left", "2px")]), json!([place("a", "other", 1.)]), 0, |r| {
            r.style("a", "left").as_deref() == Some("2px") && r.doc().nodes.get("a").and_then(|node| node.parent_id()) == Some("other")
        }),
    ];
    for (what, ours, theirs, keep, holds) in cases {
        let repo = Repo::new();
        repo.diverge(|| repo.edit(ours), || repo.edit(theirs));
        assert_eq!(git(&repo.root, &["merge", "-q", "--no-edit", "try"]).status.code(), Some(1), "{what}");
        let unmerged = git(&repo.root, &["diff", "--name-only", "--diff-filter=U"]);
        assert_eq!(String::from_utf8_lossy(&unmerged.stdout).trim(), FRAME, "{what}");
        repo.resolve(keep);
        assert!(holds(&repo), "{what}: {}", repo.file(FRAME));
    }
}

/// Git merges these lines cleanly, into a layer whose parent is gone.
#[test]
fn a_layer_added_inside_a_deleted_one_never_makes_an_invalid_file() {
    let repo = Repo::new();
    // Its line is far from what the other side takes out.
    repo.diverge(|| repo.edit(json!([delete("b")])), || repo.edit(json!([layer("0new", Some("b"), 2.)])));
    let text = |rev: &str| {
        let path = repo.root.join(".git").join(rev.replace(':', "-"));
        fs::write(&path, git(&repo.root, &["show", &format!("{rev}:{FRAME}")]).stdout).expect("version");
        path.to_str().expect("path").to_owned()
    };
    assert!(git(&repo.root, &["merge-file", "-p", &text("main"), &text("main~1"), &text("try")]).status.success(), "Git alone sees no conflict");

    assert_eq!(git(&repo.root, &["merge", "-q", "--no-edit", "try"]).status.code(), Some(1));
    let conflicted = repo.file(FRAME);
    assert!(conflicted.contains("<<<<<<< ours") && conflicted.contains("\"0new\": {") && conflicted.contains("\"inner\": {"), "both sides are in the file: {conflicted}");
    repo.resolve(1);
}

#[test]
fn rebase_and_cherry_pick_merge_layers_too() {
    let repo = Repo::new();
    repo.switch(&["-c", "try"]);
    for (name, value) in [("top", "2px"), ("height", "3px")] {
        repo.edit(json!([style("a", name, value)]));
        repo.commit(name);
    }
    repo.switch(&["main"]);
    repo.edit(json!([style("a", "left", "1px"), style("a", "width", "4px")]));
    repo.commit("Ours");
    let main = String::from_utf8(git(&repo.root, &["rev-parse", "main"]).stdout).expect("commit");

    done(&git(&repo.root, &["cherry-pick", "try~1", "try"]));
    let picked = repo.file(FRAME);
    repo.settled();
    done(&git(&repo.root, &["reset", "-q", "--hard", main.trim()]));
    repo.switch(&["try"]);
    done(&git(&repo.root, &["rebase", "-q", "main"]));
    assert_eq!(repo.file(FRAME), picked);
    repo.settled();
    assert_eq!(["left", "top", "width", "height"].map(|name| repo.style("a", name).unwrap_or_default()), ["1px", "2px", "4px", "3px"]);

    repo.edit(json!([style("a", "left", "5px")]));
    repo.commit("Clash");
    repo.switch(&["main"]);
    repo.edit(json!([style("a", "left", "6px")]));
    repo.commit("Move on");
    repo.switch(&["try"]);
    assert!(!git(&repo.root, &["rebase", "-q", "main"]).status.success());
    repo.resolve(1);
    assert_eq!(repo.style("a", "left").as_deref(), Some("5px"));
}

#[test]
fn names_images_and_layer_states_merge_in_the_design_file() {
    let repo = Repo::new();
    let state = |id: &str, locked: bool, hidden: bool| json!({ "type": "layer.setState", "id": id, "state": { "locked": locked, "hidden": hidden } });
    repo.diverge(
        || repo.edit(json!([image(&repo, "a", b"ours"), state("a", true, false), { "type": "page.setName", "name": "Flow" }])),
        || repo.edit(json!([image(&repo, "b", b"theirs"), state("a", false, true), state("c", true, false), { "type": "page.setStage", "pageId": null, "color": "#ffffff" }])),
    );
    done(&git(&repo.root, &["merge", "-q", "--no-edit", "try"]));
    repo.settled();
    let doc = repo.doc();
    let states = ["a", "c"].map(|id| (doc.layer_state(id).locked, doc.layer_state(id).hidden));
    assert_eq!((states, doc.metadata.page_one_name.as_deref(), sheet_model::assets::references(&doc).len()), ([(true, true), (true, false)], Some("Flow"), 2));
    assert!(doc.metadata.stage_colors.is_some());
}

#[test]
fn one_image_added_twice_is_one_file() {
    let repo = Repo::new();
    repo.diverge(|| repo.edit(json!([image(&repo, "a", b"icon")])), || repo.edit(json!([image(&repo, "b", b"icon")])));
    done(&git(&repo.root, &["merge", "-q", "--no-edit", "try"]));
    repo.settled();
    assert_eq!((sheet_model::assets::references(&repo.doc()).len(), repo.images().len()), (2, 1));
}

/// Git removes the file that one side has no use for, and the other side's new layer needs it.
#[test]
fn an_image_dropped_on_one_side_and_used_again_on_the_other_is_a_conflict() {
    for keep in [0, 1] {
        for dropped_here in [true, false] {
            let repo = Repo::new();
            repo.edit(json!([image(&repo, "a", b"icon"), image(&repo, "c", b"photo")]));
            repo.commit("Add images");
            let file = repo.images();
            let drop = || repo.edit(json!([style("a", "background-image", "none")]));
            let reuse = || repo.edit(json!([image(&repo, "b", b"icon")]));
            if dropped_here { repo.diverge(drop, reuse) } else { repo.diverge(reuse, drop) };

            assert_eq!(git(&repo.root, &["merge", "-q", "--no-edit", "try"]).status.code(), Some(1));
            assert_eq!(repo.images().len(), 1, "Git took the file away");
            repo.resolve(keep);
            assert_eq!(repo.images(), file);
            assert!(repo.style("b", "background-image").is_some_and(|image| image.starts_with("url(asset:")));
            // Someone without this library gets every image from the files.
            let clone = Db::in_memory().expect("db");
            clone.open_project(&repo.root).expect("open");
            assert_eq!(clone.design_files(&repo.id).expect("files").expect("linked").error, None);
        }
    }
}

/// One branch upgraded the files and the other went on in version 1.
#[test]
fn an_upgrade_merges_with_edits_in_the_earlier_version() {
    type Edit = fn(&Repo);
    type Check = fn(&Repo) -> bool;
    let cases: [(&str, Edit, Check); 7] = [
        ("an edit", |r| r.edit(json!([style("a", "left", "1px")])), |r| r.style("a", "left").as_deref() == Some("1px")),
        ("a new layer", |r| r.edit(json!([layer("d", Some("frame"), 4.)])), |r| r.doc().element("d").is_some()),
        ("a deleted layer", |r| r.edit(json!([delete("b")])), |r| r.doc().element("b").is_none()),
        ("a new image", |r| r.edit(json!([image(r, "b", b"new")])), |r| sheet_model::assets::references(&r.doc()).len() == 3),
        ("another use of the same image", |r| r.edit(json!([image(r, "b", b"icon")])), |r| sheet_model::assets::references(&r.doc()).len() == 3),
        ("an image dropped", |r| r.edit(json!([style("a", "background-image", "none")])), |r| sheet_model::assets::references(&r.doc()).len() == 1),
        ("a new frame", |r| r.edit(json!([layer("third", None, 3.), layer("leaf", Some("third"), 1.)])), |r| r.doc().element("leaf").is_some()),
    ];
    for (what, edit, holds) in cases {
        for upgraded_here in [true, false] {
            let repo = Repo::new();
            repo.edit(json!([image(&repo, "a", b"icon"), image(&repo, "c", b"icon")]));
            repo.sync();
            repo.as_version_1();
            repo.commit("Version 1");
            let edit = || edit(&repo);
            let upgrade = || repo.upgrade();
            if upgraded_here { repo.diverge(upgrade, edit) } else { repo.diverge(edit, upgrade) };
            assert_eq!(repo.file("designs/checkout/document.json").contains("\"format\": 1"), !upgraded_here, "{what}: the other branch is in version 1");

            let merge = git(&repo.root, &["merge", "-q", "--no-edit", "try"]);
            let clean = merge.status.success();
            if clean {
                repo.sync();
                // What came from version 1 is upgraded with the next edit.
                repo.edit(json!([style("other", "color", "black")]));
                repo.commit("Edit");
                repo.settled();
            } else {
                repo.resolve(usize::from(upgraded_here));
            }
            assert!(holds(&repo), "{what}: {}", repo.file(FRAME));
            assert!(repo.file("designs/checkout/document.json").contains("\"format\": 2") && !repo.file(FRAME).contains("\"id\""), "{what}");
            assert!(repo.images().iter().all(|name| name.starts_with("sha256-")), "{what}: {:?}", repo.images());
            let clone = Db::in_memory().expect("db");
            clone.open_project(&repo.root).expect("open");
            assert_eq!(clone.design_files(&repo.id).expect("files").expect("linked").error, None, "{what}");
        }
    }
}

#[test]
fn a_frame_with_layers_of_both_versions_is_merged_by_layer() {
    let repo = Repo::new();
    repo.as_version_1();
    repo.commit("Version 1");
    repo.diverge(|| repo.upgrade(), || repo.edit(json!([layer("z", Some("frame"), 9.)])));
    // As GitHub does.
    done(&git(&repo.root, &["-c", "merge.sheet.driver=git merge-file %A %O %B", "merge", "-q", "--no-edit", "try"]));
    assert_eq!(repo.file(FRAME).matches("\"id\"").count(), 1);
    repo.sync();
    done(&git(&repo.root, &["branch", "-qD", "try"]));
    repo.diverge(|| repo.edit(json!([delete("b")])), || repo.edit(json!([layer("0new", Some("b"), 1.)])));
    assert_eq!(git(&repo.root, &["merge", "-q", "--no-edit", "try"]).status.code(), Some(1));
    repo.resolve(0);
}

/// Git merges the two bases first, and gives the driver what comes of that, conflict markers included.
#[test]
fn a_base_with_a_conflict_of_its_own_never_makes_an_invalid_file() {
    let repo = Repo::new();
    repo.diverge(|| repo.edit(json!([style("c", "color", "blue")])), || repo.edit(json!([style("c", "color", "green")])));
    done(&git(&repo.root, &["tag", "ours"]));
    done(&git(&repo.root, &["tag", "theirs", "try"]));
    for (branch, other) in [("try", "ours"), ("main", "theirs")] {
        repo.switch(&[branch]);
        assert_eq!(git(&repo.root, &["merge", "-q", "--no-edit", other]).status.code(), Some(1));
        done(&git(&repo.root, &["checkout", "-q", "ours", "--", "designs"]));
        repo.commit("Both take the same");
        repo.sync();
    }
    repo.edit(json!([delete("b")]));
    repo.commit("Delete");
    repo.switch(&["try"]);
    repo.edit(json!([layer("0new", Some("b"), 1.)]));
    repo.commit("Add inside");
    repo.switch(&["main"]);
    assert_eq!(git(&repo.root, &["merge", "-q", "--no-edit", "try"]).status.code(), Some(1));
    repo.resolve(0);
}

#[test]
fn frames_on_an_added_page_merge_beside_the_page() {
    let repo = Repo::new();
    let page = json!({ "kind": "element", "id": "page", "parentId": null, "order": 3, "namespace": "html", "tag": "div", "attributes": { "data-sheet-page": "Page 2" } });
    repo.edit(json!([{ "type": "node.insert", "node": page }, layer("sub", Some("page"), 1.)]));
    repo.commit("Add a page");
    repo.diverge(|| repo.edit(json!([style("sub", "left", "1px")])), || repo.edit(json!([style("sub", "top", "2px"), layer("leaf", Some("sub"), 1.)])));
    done(&git(&repo.root, &["merge", "-q", "--no-edit", "try"]));
    repo.settled();
    assert_eq!((repo.style("sub", "left").as_deref(), repo.style("sub", "top").as_deref()), (Some("1px"), Some("2px")));
    assert_eq!(repo.doc().nodes.get("sub").and_then(|node| node.parent_id()), Some("page"));
}

#[test]
fn components_and_instances_merge_by_record() {
    let define = |id: &str| json!({ "type": "component.define", "component": { "id": id, "name": id, "templateRootIds": [format!("{id}-root")] }, "template": [
        layer(&format!("{id}-root"), None, 1.)["node"], layer(&format!("{id}-part"), Some(&format!("{id}-root")), 1.)["node"],
    ] });
    let place = |id: &str, component: &str, order: f64| json!({ "type": "instance.create", "id": id, "rootId": format!("{id}-root"), "componentId": component, "parentId": "frame", "order": order });
    let repo = Repo::new();
    repo.edit(json!([define("card"), place("one", "card", 4.)]));
    repo.commit("Add a card");
    let live = repo.doc().instances["one"].bindings.iter().find(|(_, template)| *template == "card-part").expect("copy").0.clone();
    let set = |name: &str, value: &str| json!({ "type": "instance.setOverride", "instanceId": "one", "id": live, "override": { "kind": "attributes", "attributes": {}, "properties": { name: value } } });
    repo.diverge(
        || repo.edit(json!([set("color", "blue"), define("ours"), place("two", "ours", 5.)])),
        || repo.edit(json!([layer("extra", Some("card-root"), 2.), define("theirs"), place("three", "theirs", 6.)])),
    );
    done(&git(&repo.root, &["merge", "-q", "--no-edit", "try"]));
    repo.settled();
    let doc = repo.doc();
    assert_eq!(doc.components.keys().collect::<Vec<_>>(), ["card", "ours", "theirs"]);
    assert_eq!((doc.instances.len(), doc.instances["one"].bindings.len(), doc.instances["one"].overrides.len()), (3, 3, 1));
    assert_eq!(repo.style(&live, "color").as_deref(), Some("blue"));

    // Two overrides of the same thing are a choice.
    repo.switch(&["main"]);
    done(&git(&repo.root, &["branch", "-D", "try"]));
    repo.diverge(|| repo.edit(json!([set("color", "green")])), || repo.edit(json!([set("color", "black")])));
    assert_eq!(git(&repo.root, &["merge", "-q", "--no-edit", "try"]).status.code(), Some(1));
    repo.resolve(1);
    assert_eq!(repo.style(&live, "color").as_deref(), Some("black"));
}

#[test]
fn two_records_for_the_same_layers_are_a_choice() {
    // A component whose template is `layers`, each inside the one before.
    let define = |id: &str, layers: &[&str]| {
        let template: Vec<_> = layers.iter().enumerate().map(|(at, id)| layer(id, at.checked_sub(1).map(|parent| layers[parent]), 1.)["node"].clone()).collect();
        json!({ "type": "component.define", "component": { "id": id, "name": id, "templateRootIds": [layers[0]] }, "template": template })
    };
    let conflicts = |repo: &Repo, file: &str| {
        assert_eq!(git(&repo.root, &["merge", "-q", "--no-edit", "try"]).status.code(), Some(1));
        assert!(repo.file(&format!("designs/checkout/{file}")).contains("<<<<<<<"));
        repo.resolve(0);
    };
    // A template of its own for each component, with the same layers.
    let repo = Repo::new();
    repo.diverge(|| repo.edit(json!([define("ours", &["template"])])), || repo.edit(json!([define("theirs", &["template"])])));
    conflicts(&repo, "components.json");

    // A layer that one side links, and the layer around it that the other side links.
    let repo = Repo::new();
    repo.edit(json!([define("card", &["one", "two", "three"]), define("part", &["four", "five"]), layer("leaf", Some("inner"), 1.)]));
    repo.commit("Add components");
    let link = |root: &str, component: &str| {
        let doc = repo.doc();
        let link = sheet_model::relink::LayerIndex::new(&doc).plan(&doc, root, component).expect("link");
        repo.edit(json!([link]));
    };
    repo.diverge(|| link("b", "card"), || link("inner", "part"));
    conflicts(&repo, "instances.json");

    // An override of a copy that the other side gave to an instance of its own, as its root or inside.
    let set = |repo: &Repo, copy: &str, color: &str| repo.edit(json!([{ "type": "instance.setOverride", "instanceId": "use", "id": copy,
        "override": { "kind": "attributes", "attributes": {}, "properties": { "color": color } } }]));
    let used = || {
        let repo = Repo::new();
        repo.edit(json!([define("card", &["one", "two", "three"]), define("part", &["four", "five"]),
            { "type": "instance.create", "id": "use", "rootId": "use-root", "componentId": "card", "parentId": "frame", "order": 9 }]));
        repo.commit("Use the card");
        repo
    };
    let copy = |repo: &Repo, layer: &str| repo.doc().instances["use"].bindings.iter().find(|(_, template)| *template == layer).expect("copy").0.clone();
    for layer in ["two", "three"] {
        let repo = used();
        let copy = copy(&repo, layer);
        let link = || {
            let doc = repo.doc();
            repo.edit(json!([sheet_model::relink::LayerIndex::new(&doc).plan(&doc, "two", "part").expect("link")]));
        };
        repo.diverge(link, || set(&repo, &copy, "blue"));
        conflicts(&repo, "instances.json");
        assert_eq!(repo.style(&copy, "color").as_deref(), Some("blue"));
    }

    // A copy that one side links, and the other deletes with its instance or its layer, or adds to.
    for change in [json!({ "type": "instance.delete", "id": "use" }), delete("three"), layer("more", Some("three"), 1.)] {
        let repo = used();
        repo.edit(json!([define("dot", &["six"])]));
        repo.commit("Add a dot");
        let link = || {
            let doc = repo.doc();
            repo.edit(json!([sheet_model::relink::LayerIndex::new(&doc).plan(&doc, "three", "dot").expect("link")]));
        };
        repo.diverge(link, || repo.edit(json!([change])));
        conflicts(&repo, "instances.json");
    }

    // One that Sheet left behind with a deleted layer is in nobody's way.
    let repo = used();
    set(&repo, &copy(&repo, "three"), "blue");
    repo.edit(json!([delete("three")]));
    repo.commit("Delete the layer");
    let place = |id: &str| repo.edit(json!([{ "type": "instance.create", "id": id, "rootId": format!("{id}-root"), "componentId": "part", "parentId": "frame", "order": 10 }]));
    repo.diverge(|| place("ours"), || place("theirs"));
    done(&git(&repo.root, &["merge", "-q", "--no-edit", "try"]));
    assert_eq!(repo.doc().instances.len(), 2, "not loaded yet");
    repo.settled();
    assert_eq!(repo.doc().instances.len(), 3);
}

#[test]
fn a_design_named_frames_merges_like_any_other() {
    let define = |id: &str, root: &str| json!({ "type": "component.define", "component": { "id": id, "name": id, "templateRootIds": [root] }, "template": [layer(root, None, 1.)["node"]] });
    let repo = Repo::new();
    repo.db.rename(&repo.id, "Frames").expect("rename");
    repo.edit(json!([define("b", "root")]));
    repo.commit("Name it");
    assert!(repo.root.join("designs/frames/components.json").is_file());
    repo.diverge(|| repo.edit(json!([define("a", "same")])), || repo.edit(json!([define("c", "same")])));
    assert_eq!(git(&repo.root, &["merge", "-q", "--no-edit", "try"]).status.code(), Some(1));
}

/// Git calls the driver with a new frame's path and the other side's version of the old frame.
#[test]
fn a_frame_that_git_takes_for_a_renamed_one_is_a_conflict() {
    let replace = |repo: &Repo| repo.edit(json!([delete("frame"), layer("copy", None, 1.), layer("a1", Some("copy"), 1.), layer("b1", Some("copy"), 2.),
        layer("inner1", Some("b1"), 1.), layer("c1", Some("copy"), 3.)]));
    for theirs in [json!([layer("new", Some("frame"), 9.)]), json!([style("a", "left", "1px")])] {
        for replaced_here in [true, false] {
            let repo = Repo::new();
            let edit = || repo.edit(theirs.clone());
            if replaced_here { repo.diverge(|| replace(&repo), edit) } else { repo.diverge(edit, || replace(&repo)) };
            assert_eq!(git(&repo.root, &["merge", "-q", "--no-edit", "try"]).status.code(), Some(1));
            repo.resolve(0);
        }
    }
}

/// What Sheet cannot read, or would not write back whole, is left to Git's own merge.
#[test]
fn files_that_are_not_sheets_own_merge_as_they_do_without_the_driver() {
    let newer = |text: String| text.replacen("\"tag\": \"div\"", "\"tag\": \"div\",\n    \"future\": true", 1);
    let header = "designs/checkout/document.json";
    let later = |text: String| text.replace("\"format\": 2", "\"format\": 3");
    let broken = |text: String| text.replacen("\"order\": 1.0,", "\"order\": ,", 1);
    let cases: [(&str, &str, &dyn Fn(String) -> String, Value); 5] = [
        ("a field of a newer Sheet", FRAME, &newer, json!([style("inner", "color", "blue")])),
        ("a field beside an edit", FRAME, &newer, json!([style("a", "left", "1px"), delete("a")])),
        ("a later format", header, &later, json!([{ "type": "page.setName", "name": "Flow" }])),
        ("a file that is no JSON", FRAME, &broken, json!([style("inner", "color", "blue")])),
        ("an empty file", FRAME, &|_| String::new(), json!([style("inner", "color", "blue")])),
    ];
    for (what, path, change, ours) in cases {
        let repo = Repo::new();
        done(&git(&repo.root, &["switch", "-qc", "try"]));
        fs::write(repo.root.join(path), change(repo.file(path))).expect("write");
        done(&git(&repo.root, &["commit", "-qam", "Theirs"]));
        repo.switch(&["main"]);
        repo.edit(ours);
        repo.commit("Ours");

        let merge = |config: &[&str]| {
            let output = git(&repo.root, &[config, &["merge", "-q", "--no-edit", "try"]].concat());
            let merged = (output.status.code(), repo.file(path).replace("<<<<<<< HEAD", "<<<<<<< ours").replace(">>>>>>> try", ">>>>>>> theirs"));
            done(&git(&repo.root, &["reset", "-q", "--hard", "main"]));
            if output.status.success() { done(&git(&repo.root, &["reset", "-q", "--hard", "HEAD~1"])); }
            (merged, String::from_utf8_lossy(&output.stderr).into_owned())
        };
        let start = git(&repo.root, &["rev-parse", "main"]).stdout;
        let (with, said) = merge(&[]);
        assert!(said.contains("as text"), "{what}: {said}");
        assert_eq!(git(&repo.root, &["rev-parse", "main"]).stdout, start, "{what}");
        done(&git(&repo.root, &["config", "--unset", "merge.sheet.driver"]));
        assert_eq!(with, merge(&[]).0, "{what}");
    }
}

/// Nothing was merged, so nothing may look merged.
#[test]
fn a_command_that_is_set_up_wrong_changes_nothing() {
    let repo = Repo::new();
    repo.diverge(|| repo.edit(json!([style("a", "left", "1px")])), || repo.edit(json!([style("a", "top", "2px")])));
    let driver = String::from_utf8(git(&repo.root, &["config", "merge.sheet.driver"]).stdout).expect("driver");
    done(&git(&repo.root, &["config", "merge.sheet.driver", driver.trim().trim_end_matches(" %P")]));
    let before = repo.file(FRAME);
    let merge = git(&repo.root, &["merge", "-q", "--no-edit", "try"]);
    assert!(!merge.status.success() && String::from_utf8_lossy(&merge.stderr).contains("merge-driver %O %A %B %P"), "{merge:?}");
    assert_eq!(repo.file(FRAME), before);
}
