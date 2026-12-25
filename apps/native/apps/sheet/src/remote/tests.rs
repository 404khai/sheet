use super::*;
use sheet_db::Applied;
use sheet_db::comments::Anchor;
use sheet_model::{Operation, Transaction, guest::Change};
use std::sync::Arc;

/// The owner's library and the one shared design, with the states a page would be sent.
struct Owner {
    db: Db,
    design: String,
    turn: u64,
    sent: Option<(Arc<Document>, Beside)>,
}

impl Owner {
    fn new() -> Self {
        let db = Db::in_memory().expect("library");
        let design = db.create("Poster").expect("design").id;
        Self { db, design, turn: 0, sent: None }
    }

    fn doc(&self) -> Arc<Document> { self.db.current_design(&self.design).expect("design").1 }

    fn state(&mut self) -> Vec<Update> {
        let (doc, beside) = (self.doc(), self.db.beside(&self.design).expect("beside"));
        let update = Update {
            document: self.sent.is_none().then(|| Box::new(Document::clone(&doc))),
            change: self.sent.as_ref().and_then(|(before, _)| Change::between(before, &doc)),
            turn: Some(self.turn),
            beside: Some(serde_json::to_value(&beside).expect("json")),
            ..Update::default()
        };
        self.sent = Some((doc, beside));
        vec![update]
    }

    fn answer(&mut self, out: &Outgoing) -> Answer {
        let out = Outgoing::decode(&out.encode().expect("encode")).expect("decode");
        let author = "user".to_owned();
        match self.db.apply_edit(&self.design, &out.edit, &out.files, &author) {
            Ok(()) => { self.turn += 1; Answer::Saved(self.turn) }
            Err(e) => Answer::Refused(e.to_string()),
        }
    }

    fn edit(&mut self, name: &str) {
        let revision = self.db.revision(&self.design).expect("read").expect("live");
        assert!(matches!(self.db.apply(&self.design, revision, &page_name(name), "editor"), Ok(Applied::Applied { .. })));
        self.turn += 1;
    }
}

fn page_name(name: &str) -> Transaction {
    Transaction::new("Rename page", vec![Operation::PageSetName { name: Some(name.into()) }])
}

fn stage(color: &str) -> Transaction {
    Transaction::new("Stage", vec![Operation::PageSetStage { page_id: None, color: Some(color.into()) }])
}

fn page(owner: &mut Owner) -> (Db, Remote) {
    let mut db = Db::in_memory().expect("copy");
    db.record_edits();
    let mut remote = Remote::new(owner.design.clone());
    remote.receive(&db, owner.state()).expect("open");
    (db, remote)
}

fn commit(db: &Db, design: &str, tx: &Transaction) {
    let revision = db.revision(design).expect("read").expect("copy");
    assert!(matches!(db.apply(design, revision, tx, "editor"), Ok(Applied::Applied { .. })));
}

fn shown(db: &Db, design: &str) -> Arc<Document> { db.current_design(design).expect("copy").1 }

/// Everything but the time each side stamped.
fn same(a: &Document, b: &Document) -> bool {
    let mut a = a.clone();
    a.metadata.updated_at = b.metadata.updated_at;
    a == *b
}

#[test]
fn edits_from_both_sides_end_in_the_same_design() {
    let mut owner = Owner::new();
    let (db, mut remote) = page(&mut owner);
    let design = owner.design.clone();
    commit(&db, &design, &stage("#112233"));
    commit(&db, &design, &page_name("Mine"));
    let first = remote.next(&db).expect("an edit to send");
    assert!(remote.next(&db).is_none(), "edits go one at a time");
    owner.edit("Theirs");
    remote.receive(&db, owner.state()).expect("held");
    assert_eq!(shown(&db, &design).metadata.page_one_name.as_deref(), Some("Mine"));
    let answer = owner.answer(&first);
    assert_eq!(remote.answered(&db, answer).expect("answer"), None);
    let after = shown(&db, &design);
    assert_eq!(after.metadata.page_one_name.as_deref(), Some("Mine"), "an edit still waiting stays on top");
    let second = remote.next(&db).expect("the next edit");
    let answer = owner.answer(&second);
    remote.answered(&db, answer).expect("answer");
    remote.receive(&db, owner.state()).expect("state");
    assert!(same(&owner.doc(), &shown(&db, &design)));
    assert_eq!(owner.doc().metadata.page_one_name.as_deref(), Some("Mine"));
    assert_eq!((remote.unsaved(), remote.waiting.len()), (0, 0));
}

#[test]
fn a_state_that_only_confirms_an_edit_leaves_the_copy_alone() {
    let mut owner = Owner::new();
    let (db, mut remote) = page(&mut owner);
    let design = owner.design.clone();
    commit(&db, &design, &page_name("Mine"));
    let sent = remote.next(&db).expect("edit");
    let revision = db.revision(&design).expect("read");
    let answer = owner.answer(&sent);
    remote.answered(&db, answer).expect("answer");
    remote.receive(&db, owner.state()).expect("state");
    assert_eq!(db.revision(&design).expect("read"), revision);
}

#[test]
fn a_lost_answer_is_asked_for_again_and_applies_once() {
    let mut owner = Owner::new();
    let (db, mut remote) = page(&mut owner);
    let design = owner.design.clone();
    commit(&db, &design, &page_name("Once"));
    let sent = remote.next(&db).expect("edit");
    owner.answer(&sent);
    let revision = owner.db.revision(&design).expect("read");
    remote.answered(&db, Answer::Lost).expect("lost");
    let again = remote.next(&db).expect("sent again");
    assert_eq!(sent, again);
    let answer = owner.answer(&again);
    assert!(matches!(answer, Answer::Saved(_)));
    remote.answered(&db, answer).expect("answer");
    assert_eq!(owner.db.revision(&design).expect("read"), revision);
}

#[test]
fn cloud_ack_and_echo_advance_the_queue_once_and_survive_reload() {
    let mut owner = Owner::new();
    let (db, mut remote) = page(&mut owner);
    let design = &owner.design.clone();
    commit(&db, design, &page_name("Cloud"));
    commit(&db, design, &stage("#112233"));
    let first = remote.next(&db).expect("first");
    owner.sent = None;
    let snapshot = owner.state();
    remote.receive_snapshot(&db, snapshot.clone(), Some(vec![first.clone()])).expect("echo");
    remote.answered(&db, Answer::Queued).expect("queued");
    assert_eq!(remote.unsaved(), 1);
    assert_eq!(remote.durable, [first.clone()]);
    let second = remote.next(&db).expect("second");
    remote.answered(&db, Answer::Full).expect("full");
    assert!(remote.full);
    assert_eq!(remote.unsaved(), 1);
    assert_eq!(remote.next(&db), Some(second.clone()));
    let edits = vec![first.clone(), second.clone()];
    remote.receive_snapshot(&db, snapshot.clone(), Some(edits.clone())).expect("echo");
    remote.answered(&db, Answer::Lost).expect("lost");
    assert!(remote.next(&db).is_none());
    assert!(remote.cloud);
    let fresh_db = Db::in_memory().expect("new tab");
    let mut fresh = Remote::new(design.clone());
    fresh.receive_snapshot(&fresh_db, snapshot, Some(edits)).expect("restore");
    assert_eq!(shown(&fresh_db, design).metadata.page_one_name.as_deref(), Some("Cloud"));
    assert!(same(&shown(&fresh_db, design), &shown(&db, design)));
    assert_eq!(fresh.unsaved(), 0);
    owner.answer(&first);
    owner.answer(&second);
    owner.sent = None;
    fresh.receive(&fresh_db, owner.state()).expect("online");
    assert!(!fresh.cloud);
    assert!(fresh.durable.is_empty());
    assert!(same(&owner.doc(), &shown(&fresh_db, design)));
}

#[test]
fn a_refused_edit_leaves_the_copy_as_the_owner_has_it() {
    let mut owner = Owner::new();
    let (db, mut remote) = page(&mut owner);
    let design = owner.design.clone();
    commit(&db, &design, &page_name("Refused"));
    commit(&db, &design, &stage("#112233"));
    remote.next(&db).expect("edit");
    let told = remote.answered(&db, Answer::Refused("No".into())).expect("refusal");
    assert_eq!(told.as_deref(), Some("No"));
    let doc = shown(&db, &design);
    assert_eq!(doc.metadata.page_one_name, None);
    assert!(!same(&doc, &owner.doc()), "the edit after it still waits");
    let next = remote.next(&db).expect("the edit after it");
    let answer = owner.answer(&next);
    remote.answered(&db, answer).expect("answer");
    remote.receive(&db, owner.state()).expect("state");
    assert!(same(&owner.doc(), &shown(&db, &design)));
}

#[test]
fn comments_assets_and_names_travel_and_keep_their_authors() {
    let mut owner = Owner::new();
    let design = owner.design.clone();
    let anchor = Anchor::Region { node_ids: Vec::new(), page_id: None, rect: [1., 2., 3., 4.] };
    owner.db.create_comment_thread(&design, sheet_db::comments::NewComment {
        anchor: anchor.clone(), label: "Page 1", body: "From the owner", author: "user", markup: Vec::new(), assign: None,
    }).expect("owner's comment");
    let (db, mut remote) = page(&mut owner);
    assert_eq!(db.comments(&design).expect("comments")[0].author, "user");
    db.create_comment_thread(&design, sheet_db::comments::NewComment {
        anchor, label: "Page 1", body: "@claude look here", author: "user", markup: Vec::new(), assign: Some("claude"),
    }).expect("the page's comment");
    let asset = db.create_asset(Some(&design), "dot.png", "image/png", b"picture").expect("asset");
    db.rename(&design, "Banner").expect("rename");
    while let Some(out) = remote.next(&db) {
        let answer = owner.answer(&out);
        assert!(matches!(answer, Answer::Saved(_)));
        remote.answered(&db, answer).expect("answer");
    }
    remote.receive(&db, owner.state()).expect("state");
    let theirs = owner.db.comments(&design).expect("comments");
    assert!(matches!(theirs[1].status, sheet_db::comments::Status::Assigned { .. }), "agents get work from either side");
    assert_eq!(db.comments(&design).expect("comments").iter().map(|c| c.author.clone()).collect::<Vec<_>>(), ["user", "user"]);
    assert_eq!(owner.db.asset_bytes(&asset).expect("asset").expect("stored").1, b"picture");
    assert_eq!(db.asset_bytes(&asset).expect("asset").expect("kept").1, b"picture");
    assert_eq!(owner.db.design_name(&design).expect("name"), "Banner");
    assert_eq!(db.design_name(&design).expect("name"), "Banner");
}

#[test]
fn a_resent_edit_the_owner_has_since_changed_shows_what_the_owner_has() {
    let mut owner = Owner::new();
    let (db, mut remote) = page(&mut owner);
    let design = owner.design.clone();
    commit(&db, &design, &page_name("Mine"));
    let sent = remote.next(&db).expect("edit");
    owner.answer(&sent);
    owner.edit("Theirs");
    remote.receive(&db, owner.state()).expect("held");
    remote.answered(&db, Answer::Lost).expect("lost");
    remote.next(&db).expect("sent again");
    let turn = owner.turn;
    remote.answered(&db, Answer::Saved(turn)).expect("answer");
    assert_eq!(remote.unsaved(), 0);
    assert_eq!(shown(&db, &design).metadata.page_one_name.as_deref(), Some("Theirs"));
}

#[test]
fn a_resent_grid_edit_the_owner_has_since_changed_shows_theirs() {
    let mut owner = Owner::new();
    let frame = Transaction::new("Frame", vec![Operation::NodeInsert { node: sheet_model::Node::Element(sheet_model::ElementNode {
        id: "frame".into(), parent_id: None, order: 1., namespace: sheet_model::Namespace::Html, tag: "section".into(),
        attributes: Default::default(), styles: Default::default(),
    }) }]);
    commit(&owner.db, &owner.design.clone(), &frame);
    let (db, mut remote) = page(&mut owner);
    let design = owner.design.clone();
    let grid = |spacing| [sheet_db::frame_grids::Grid { spacing, rgb: 0, opacity: 50, visible: true }];
    db.set_frame_grids(&design, "frame", &grid(8)).expect("mine");
    let sent = remote.next(&db).expect("edit");
    owner.answer(&sent);
    owner.db.set_frame_grids(&design, "frame", &grid(20)).expect("theirs");
    owner.turn += 1;
    remote.receive(&db, owner.state()).expect("held");
    remote.answered(&db, Answer::Lost).expect("lost");
    remote.next(&db).expect("sent again");
    let turn = owner.turn;
    remote.answered(&db, Answer::Saved(turn)).expect("answer");
    assert_eq!(remote.unsaved(), 0);
    assert_eq!(db.frame_grids(&design).expect("grids"), owner.db.frame_grids(&design).expect("grids"));
}

#[test]
fn a_design_made_on_the_page_keeps_edits_from_before_the_owner_had_it() {
    let doc = Document::empty("design_page", "Untitled", 1.);
    let mut db = Db::in_memory().expect("copy");
    db.record_edits();
    db.seed(&doc.id, &doc).expect("seed");
    let mut remote = Remote::made(doc);
    commit(&db, "design_page", &page_name("Early"));
    assert!(remote.next(&db).is_none(), "nothing is sent before the owner has the design");
    let mut owner = Owner::new();
    owner.design = owner.db.create_as("design_page".into(), "Untitled").expect("made").id;
    remote.receive(&db, owner.state()).expect("state");
    assert_eq!(shown(&db, "design_page").metadata.page_one_name.as_deref(), Some("Early"));
    let sent = remote.next(&db).expect("the early edit");
    let answer = owner.answer(&sent);
    remote.answered(&db, answer).expect("answer");
    remote.receive(&db, owner.state()).expect("state");
    assert!(same(&owner.doc(), &shown(&db, "design_page")));
}

#[test]
fn a_design_fetched_ahead_has_every_update_that_came_with_it() {
    let mut owner = Owner::new();
    let mut updates = owner.state();
    owner.edit("Moved on");
    updates.extend(owner.state());
    let kept = Remote::new(owner.design.clone()).preview(updates, Vec::new()).expect("kept");
    assert_eq!(kept.document.pages()[0].name, "Moved on");
}

#[test]
fn a_kept_design_opens_at_once_and_its_edits_wait_for_the_owner() {
    let mut owner = Owner::new();
    let mut mine = Db::in_memory().expect("page");
    mine.record_edits();
    let mut first = Remote::new(owner.design.clone());
    assert!(first.kept().is_none());
    first.receive(&mine, owner.state()).expect("state");
    let kept = serde_json::to_vec(&first.kept().expect("kept")).expect("json");

    // The next visit starts with nothing but what was kept, and the owner has moved on.
    owner.edit("Moved on");
    owner.sent = None;
    let mut mine = Db::in_memory().expect("page");
    mine.record_edits();
    let mut remote = Remote::new(owner.design.clone());
    remote.recall(&mine, serde_json::from_slice(&kept).expect("kept")).expect("recall");
    assert!(remote.open() && remote.line == Line::Opening);
    let revision = mine.revision(&owner.design).expect("read").expect("here");
    assert!(matches!(mine.apply(&owner.design, revision, &stage("#123456"), "user"), Ok(Applied::Applied { .. })));
    assert!(remote.next(&mine).is_none());
    // The start of the owner's answer is not an answer yet.
    remote.receive(&mine, Vec::new()).expect("part");
    assert!(remote.next(&mine).is_none());
    assert_eq!(remote.unsaved(), 1);
    // Only what the owner has is kept again.
    assert_eq!(serde_json::to_vec(&remote.kept().expect("kept")).expect("json"), kept);

    remote.receive(&mine, owner.state()).expect("state");
    let doc = mine.current_design(&owner.design).expect("design").1;
    assert_eq!(doc.pages()[0].name, "Moved on");
    assert_ne!(*doc, *owner.doc());
    let out = remote.next(&mine).expect("edit");
    let answer = owner.answer(&out);
    remote.answered(&mine, answer).expect("answered");
    remote.receive(&mine, owner.state()).expect("state");
    assert_eq!(remote.unsaved(), 0);
    // A late copy never replaces what the owner sent.
    remote.recall(&mine, serde_json::from_slice(&kept).expect("kept")).expect("recall");
    assert_eq!(mine.current_design(&owner.design).expect("design").1.pages()[0].name, "Moved on");
}
