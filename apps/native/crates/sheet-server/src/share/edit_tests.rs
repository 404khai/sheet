use sheet_db::comments::{Anchor, NewComment};
use sheet_db::remote::{Edit, Outgoing};
use sheet_model::{Node, Operation, Transaction, html};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;

use super::*;

struct Shared {
    _dir: tempfile::TempDir,
    db: Db,
    id: String,
    viewer: Viewer,
}

fn shared() -> Shared {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let id = db.create("Shared").expect("design").id;
    let doc = db.live_document(&id).expect("document").1;
    let plan = doc.import_html("<section><p>Shown</p><p hidden>Draft</p></section>", html::Target::Append { parent: None }).expect("import");
    db.apply(&id, 0, &Transaction::new("Start", plan.operations), "user").expect("start");
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    Shared { _dir: dir, db, id, viewer }
}

impl Shared {
    fn target(&self) -> Target { Target { design: self.id.clone(), page: None } }

    fn post(&self, link: &Link, action: &str, body: &[u8]) -> (u16, String) {
        let addr = self.viewer.server.server_addr().to_ip().expect("loopback");
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream.set_read_timeout(Some(Duration::from_secs(10))).expect("timeout");
        write!(stream, "POST /design/{}/{action} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nX-Sheet-Guest: {:032x}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.id, self.viewer.host(), link.token, 7, body.len()).expect("head");
        stream.write_all(body).expect("body");
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") { assert!(reader.read_line(&mut head).expect("header") > 0); }
        let mut text = String::new();
        reader.read_to_string(&mut text).expect("text");
        (head.split_whitespace().nth(1).expect("status").parse().expect("number"), text)
    }

    fn edit(&self, link: &Link, edit: Edit) -> (u16, String) {
        self.post(link, "edit", &Outgoing { edit, files: vec![] }.encode().expect("encode"))
    }

    fn document(&self) -> (i64, Arc<Document>) { self.db.live_document(&self.id).expect("document") }

    fn text(&self, value: &str) -> Edit {
        let doc = self.document().1;
        let id = doc.nodes.iter().find(|(_, n)| matches!(n, Node::Text(t) if t.text == "Shown")).map(|(id, _)| id.clone()).expect("text");
        let patch = sheet_model::ops::NodePatch::Text { text: value.into() };
        Edit::Canvas { transaction: Transaction::new("Edit text", vec![Operation::NodePatch { id, patch }]), assets: vec![] }
    }
}

#[test]
fn a_view_link_cannot_write_export_or_read_comment_pictures() {
    let s = shared();
    let view = s.viewer.share(s.target()).expect("view");
    let _edit = s.viewer.share_editing(s.target()).expect("edit");
    let before = s.document();
    assert!(!view.editable() && view.url().contains("/design/"));
    assert_eq!(s.edit(&view, s.text("Taken")).0, 403);
    assert_eq!(s.edit(&view, Edit::Rename { name: "Taken".into() }).0, 403);
    assert_eq!(s.post(&view, "export", br#"{"format":"json","root":null,"scale":1}"#).0, 403);
    assert_eq!(s.post(&view, "live", b"").0, 404);
    let addr = s.viewer.server.server_addr().to_ip().expect("loopback");
    let mut stream = TcpStream::connect(addr).expect("connect");
    write!(stream, "GET /design/{}/picture HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nX-Sheet-Image: a/b\r\nConnection: close\r\n\r\n", s.id, s.viewer.host(), view.token).expect("send");
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).expect("answer");
    assert!(answer.contains(" 403 "), "{answer}");
    assert_eq!(s.document(), before);
}

#[test]
fn an_edit_is_saved_once_as_the_guest_and_keeps_what_else_changed() {
    let s = shared();
    let link = s.viewer.share_editing(s.target()).expect("link");
    assert!(link.editable() && link.url().contains("/edit/"));
    let edit = s.text("From the page");
    // The owner changes something else first. The page has not seen it.
    let doc = s.document();
    let plan = doc.1.import_html("<p>Owner</p>", html::Target::Append { parent: None }).expect("import");
    s.db.apply(&s.id, doc.0, &Transaction::new("Owner", plan.operations), "user").expect("owner");
    let hidden = |d: &Document| d.nodes.values().any(|n| matches!(n, Node::Text(t) if t.text == "Draft"));
    let (status, answer) = s.edit(&link, edit.clone());
    assert_eq!(status, 200, "{answer}");
    let (revision, saved) = s.document();
    let texts: Vec<_> = saved.nodes.values().filter_map(|n| match n { Node::Text(t) => Some(t.text.as_str()), _ => None }).collect();
    assert!(texts.contains(&"From the page") && texts.contains(&"Owner") && hidden(&saved), "{texts:?}");
    assert_eq!(s.edit(&link, edit).0, 200);
    assert_eq!(s.document().0, revision, "a resent edit is not applied again");
}

#[test]
fn unreadable_and_impossible_edits_are_refused_with_a_reason() {
    let s = shared();
    let link = s.viewer.share_editing(s.target()).expect("link");
    let before = s.document();
    assert_eq!(s.post(&link, "edit", b"nonsense").0, 400);
    let gone = Edit::Canvas { transaction: Transaction::new("Delete", vec![Operation::NodeDelete { id: "node_missing".into() }]), assets: vec![] };
    let (status, reason) = s.edit(&link, gone);
    assert_eq!(status, 409);
    assert!(!reason.is_empty());
    assert_eq!(s.edit(&link, Edit::Rename { name: " ".into() }).0, 409);
    let missing_file = Edit::AddAsset { asset: sheet_db::remote::AssetInfo { id: "asset_1".into(), name: "a.png".into(), media_type: "image/png".into(), size: 1 } };
    assert_eq!(s.edit(&link, missing_file).0, 409);
    assert_eq!(s.document(), before);
}

#[test]
fn an_edit_link_opens_one_design_and_stops_when_revoked() {
    let s = shared();
    let other = s.db.create("Private").expect("design").id;
    let link = s.viewer.share_editing(s.target()).expect("link");
    let body = Outgoing { edit: Edit::Rename { name: "Taken".into() }, files: vec![] }.encode().expect("encode");
    let elsewhere = Shared { id: other.clone(), _dir: tempfile::tempdir().expect("dir"), db: s.db, viewer: s.viewer };
    assert_eq!(elsewhere.post(&link, "edit", &body).0, 403);
    assert_eq!(elsewhere.db.design_name(&other).expect("name"), "Private");
    let s = Shared { id: s.id, ..elsewhere };
    let copy = Link { state: link.state.clone(), token: link.token.clone(), design: link.design.clone() };
    drop(link);
    assert_eq!(s.post(&copy, "edit", &body).0, 403);
    assert_eq!(s.db.design_name(&s.id).expect("name"), "Shared");
}

#[test]
fn guests_who_edit_comment_as_themselves_and_export_the_saved_design() {
    let s = shared();
    let link = s.viewer.share_editing(s.target()).expect("link");
    let anchor = Anchor::Region { page_id: None, rect: [0., 0., 20., 20.], node_ids: vec![] };
    s.db.create_comment_with_images(&s.id, NewComment { anchor: anchor.clone(), label: "Page", body: "Owner's", author: "user", markup: vec![], assign: None }, &[]).expect("comment");
    let said = Edit::Comment { id: "thread_page".into(), message: "message_page".into(), anchor, label: "Page".into(), body: "Guest's".into(), markup: vec![], pictures: vec![] };
    let (status, reason) = s.edit(&link, said);
    assert_eq!(status, 200, "{reason}");
    let comments = s.db.comments(&s.id).expect("comments");
    assert_eq!(comments.len(), 2);
    let guest = comments.iter().find(|c| c.id == "thread_page").expect("guest's");
    assert_ne!(guest.messages[0].author, "user");
    let (status, code) = s.post(&link, "export", br#"{"format":"html","root":null,"scale":1}"#);
    assert_eq!(status, 200, "{code}");
    assert!(code.contains("Shown"));
    assert_eq!(s.post(&link, "export", br#"{"format":"html","root":null,"scale":400}"#).0, 400);
}
