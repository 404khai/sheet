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
        self.post(link, "edit", &Outgoing::new(edit, vec![]).encode().expect("encode"))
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
    let body = Outgoing::new(Edit::Rename { name: "Taken".into() }, vec![]).encode().expect("encode");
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

impl Shared {
    fn picture(&self, src: &str) -> Edit {
        let plan = self.document().1.import_html(&format!("<img src=\"{src}\">"), html::Target::Append { parent: None }).expect("import");
        Edit::Canvas { transaction: Transaction::new("Insert picture", plan.operations), assets: vec![] }
    }
}

#[test]
fn a_rename_sent_twice_does_not_undo_a_later_one() {
    let s = shared();
    let link = s.viewer.share_editing(s.target()).expect("link");
    let body = Outgoing::new(Edit::Rename { name: "Guest's".into() }, vec![]).encode().expect("encode");
    assert_eq!(s.post(&link, "edit", &body).0, 200);
    s.db.rename(&s.id, "Owner's").expect("rename");
    assert_eq!(s.post(&link, "edit", &body).0, 200);
    assert_eq!(s.db.design_name(&s.id).expect("name"), "Owner's");
}

#[test]
fn a_guest_cannot_bring_in_a_picture_from_another_design() {
    let s = shared();
    let other = s.db.create("Private").expect("design").id;
    let secret = s.db.create_asset(Some(&other), "secret.png", "image/png", b"secret").expect("asset");
    let link = s.viewer.share_editing(s.target()).expect("link");
    let before = s.document();
    for src in [format!("asset:{secret}"), format!("/api/asset/{secret}")] {
        let (status, reason) = s.edit(&link, s.picture(&src));
        assert_eq!(status, 409, "{reason}");
    }
    assert_eq!(s.document(), before);
    // One the owner put there is the guest's to remove and bring back.
    let src = format!("asset:{secret}");
    let Edit::Canvas { transaction, .. } = s.picture(&src) else { unreachable!() };
    s.db.apply(&s.id, before.0, &transaction, "user").expect("owner's picture");
    let node = s.document().1.nodes.values().find(|n| n.as_element().is_some_and(|e| e.tag == "img")).expect("picture").clone();
    let change = |label, op| Edit::Canvas { transaction: Transaction::new(label, vec![op]), assets: vec![] };
    assert_eq!(s.edit(&link, change("Delete", Operation::NodeDelete { id: node.id().into() })).0, 200);
    let (status, reason) = s.edit(&link, change("Undo Delete", Operation::NodeInsert { node }));
    assert_eq!(status, 200, "{reason}");
}

#[test]
fn a_guests_picture_address_never_reaches_the_owners_network_or_files() {
    let s = shared();
    let link = s.viewer.share_editing(s.target()).expect("link");
    let inside = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("listener");
    inside.set_nonblocking(true).expect("nonblocking");
    let web = format!("http://{}/private.png", inside.local_addr().expect("address"));
    let file = s._dir.path().join("private.png");
    ::image::RgbaImage::new(1, 1).save(&file).expect("file");
    let file = file.to_str().expect("path").to_owned();
    for src in [&web, &file] {
        let (status, reason) = s.edit(&link, s.picture(src));
        assert_eq!(status, 200, "{reason}");
    }
    for format in ["html", "svg"] {
        let (status, _) = s.post(&link, "export", format!(r#"{{"format":"{format}","root":null,"scale":1}}"#).as_bytes());
        assert!(matches!(status, 200 | 409), "{status}");
    }
    let path = s._dir.path().join("sheet.db");
    let assets: sheet_render::AssetSource = Arc::new(|_| None);
    assert!(sheet_render::Images::new(assets.clone(), false).get(&file).is_some(), "the owner's own path loads");
    let images = sheet_render::Images::new(assets, false).guarded(move |src| Db::is_guest_source(&path, src));
    assert!(images.get(&web).is_none() && images.get(&file).is_none());
    assert_eq!(inside.accept().expect_err("no connection").kind(), std::io::ErrorKind::WouldBlock);
}

#[test]
fn a_picture_address_in_a_variable_is_a_guests_too() {
    let s = shared();
    let link = s.viewer.share_editing(s.target()).expect("link");
    let path = s._dir.path().join("sheet.db");
    let mine = "/pictures/mine.png";
    let other = s.db.create("Other").expect("design").id;
    let plan = s.db.live_document(&other).expect("document").1.import_html(&format!("<img src='{mine}'>"), html::Target::Append { parent: None }).expect("import");
    s.db.apply(&other, 0, &Transaction::new("Picture", plan.operations), "user").expect("picture");
    assert!(!Db::is_guest_source(&path, "/built/from/parts.png"), "nobody else has edited here");

    let styled = |style: &str| {
        let plan = s.document().1.import_html(&format!("<div style=\"{style}\"></div>"), html::Target::Append { parent: None }).expect("import");
        Edit::Canvas { transaction: Transaction::new("Insert", plan.operations), assets: vec![] }
    };
    for style in ["--p:http://10.0.0.1/a.png;background-image:url(var(--p))", "--a:/built/from;background-image:url(var(--a)/parts.png)"] {
        let (status, reason) = s.edit(&link, styled(style));
        assert_eq!(status, 200, "{reason}");
    }
    assert!(Db::is_guest_source(&path, "http://10.0.0.1/a.png"));
    assert!(Db::is_guest_source(&path, "/built/from/parts.png"));

    assert_eq!(s.edit(&link, s.picture(mine)).0, 200);
    assert!(!Db::is_guest_source(&path, mine), "a guest naming it doesn't take it from the other design");
}

#[test]
fn a_delete_sent_twice_spares_a_later_picture_with_the_same_id() {
    let s = shared();
    let link = s.viewer.share_editing(s.target()).expect("link");
    let asset = sheet_db::remote::AssetInfo { id: "asset_reused".into(), name: "a.png".into(), media_type: "image/png".into(), size: 7 };
    let add = || s.db.apply_edit(&s.id, &Edit::AddAsset { asset: asset.clone() }, &[b"picture".to_vec()], "user").expect("asset");
    add();
    let delete = Outgoing::new(Edit::DeleteAsset { id: "asset_reused".into() }, vec![]).encode().expect("encode");
    assert_eq!(s.post(&link, "edit", &delete).0, 200);
    assert!(s.db.asset_bytes("asset_reused").expect("read").is_none());
    add();
    assert_eq!(s.post(&link, "edit", &delete).0, 200);
    assert!(s.db.asset_bytes("asset_reused").expect("read").is_some());
}
