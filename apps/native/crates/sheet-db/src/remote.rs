//! Editing a design from a page elsewhere. The page keeps a copy of one design in memory, and
//! every edit made to that copy is also an [`Edit`] the owner's library applies for itself.
//! The library decides what a design is; the copy starts over from each state it sends.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sheet_model::{Document, Transaction};

use crate::comments::{Anchor, Markup, NewComment, NewImage};
use crate::frame_grids::Grid;
use crate::{Applied, AssetScope, Db, DbError, ImportAsset, LOCAL_USER, sql};

/// How often an edit is tried on a design that others keep changing.
const TRIES: usize = 16;
const OWNER: &str = "Owner";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetInfo {
    pub id: String,
    pub name: String,
    pub media_type: String,
    #[serde(default)]
    pub size: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Picture {
    pub id: String,
    pub name: String,
}

/// One change to a design. Ids are chosen where the edit is made, so both copies agree on them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Edit {
    /// Followed by each asset's bytes.
    Canvas { transaction: Transaction, #[serde(default)] assets: Vec<AssetInfo> },
    /// Followed by the asset's bytes.
    AddAsset { asset: AssetInfo },
    DeleteAsset { id: String },
    Rename { name: String },
    Grids { frame: String, grids: Vec<Grid> },
    /// Followed by each picture and then its thumbnail.
    Comment { id: String, message: String, anchor: Anchor, label: String, body: String, #[serde(default)] markup: Vec<Markup>, #[serde(default)] pictures: Vec<Picture> },
    /// Followed by each picture and then its thumbnail.
    Reply { thread: String, message: String, body: String, #[serde(default)] pictures: Vec<Picture> },
    Resolve { thread: String, resolved: bool },
    DeleteComment { thread: String },
}

/// An edit with the bytes that travel beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Outgoing {
    pub edit: Edit,
    pub files: Vec<Vec<u8>>,
}

#[derive(Serialize, Deserialize)]
struct Head {
    edit: Edit,
    files: Vec<usize>,
}

impl Outgoing {
    /// A line of JSON, then the files one after another.
    pub fn encode(&self) -> Result<Vec<u8>, DbError> {
        let head = Head { edit: self.edit.clone(), files: self.files.iter().map(Vec::len).collect() };
        let mut out = serde_json::to_vec(&head).map_err(|e| DbError::Invalid(format!("Could not send this edit ({e}).")))?;
        out.push(b'\n');
        for file in &self.files { out.extend_from_slice(file); }
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, DbError> {
        let unreadable = || DbError::Invalid("This edit could not be read. Reload the page and try again.".into());
        let end = bytes.iter().position(|b| *b == b'\n').ok_or_else(unreadable)?;
        let head: Head = serde_json::from_slice(&bytes[..end]).map_err(|_| unreadable())?;
        let mut rest = &bytes[end + 1..];
        let mut files = Vec::with_capacity(head.files.len().min(64));
        for len in head.files {
            let (file, after) = rest.split_at_checked(len).ok_or_else(unreadable)?;
            files.push(file.to_vec());
            rest = after;
        }
        if !rest.is_empty() { return Err(unreadable()); }
        Ok(Self { edit: head.edit, files })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    id: String,
    anchor: String,
    label: String,
    status: String,
    markup: String,
    created_at: i64,
    updated_at: i64,
    messages: Vec<Said>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Said {
    id: String,
    author: String,
    body: String,
    created_at: i64,
    edited_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    agreements: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pictures: Vec<(String, String, u32, u32)>,
}

/// What an editor shows of a design besides its document.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Beside {
    threads: Vec<Thread>,
    grids: HashMap<String, Vec<Grid>>,
    pub assets: Vec<AssetInfo>,
}

impl Beside {
    /// The same threads as `author` reads them: their own messages are "user", as everyone's
    /// are in their own library, and the owner's are not.
    pub fn seen_by(&self, author: &str) -> Self {
        let mine = session(author);
        let name = |stored: &str| match session(stored) {
            Some(_) if session(stored) == mine => "user".to_owned(),
            Some(_) => stored.to_owned(),
            None if stored == "user" => OWNER.to_owned(),
            None => stored.to_owned(),
        };
        let mut seen = self.clone();
        for said in seen.threads.iter_mut().flat_map(|t| &mut t.messages) {
            said.author = name(&said.author);
            for agreed in &mut said.agreements { *agreed = name(agreed); }
        }
        seen
    }
}

/// The part of an author key that names its session, apart from the display name.
fn session(author: &str) -> Option<&str> {
    let (digest, _) = author.strip_prefix("mcp:")?.split_once(':')?;
    (digest.len() == 64).then_some(digest)
}

fn missing() -> DbError {
    DbError::Invalid("This edit came without its files. Try it again.".into())
}

fn images(pictures: &[Picture], files: &[Vec<u8>]) -> Result<(Vec<NewImage>, Vec<String>), DbError> {
    if files.len() != pictures.len() * 2 { return Err(missing()); }
    Ok(pictures.iter().zip(files.chunks_exact(2)).map(|(p, pair)| (NewImage {
        name: p.name.clone(), png: pair[0].clone(), thumbnail: pair[1].clone(),
    }, p.id.clone())).unzip())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

#[derive(Default)]
pub(super) struct Outbox(Option<RefCell<Vec<Outgoing>>>);

impl Outbox {
    pub(super) fn push(&self, edit: impl FnOnce() -> Outgoing) {
        if let Some(sent) = &self.0 && let Ok(mut sent) = sent.try_borrow_mut() { sent.push(edit()); }
    }
}

pub(super) fn attached(assets: &[ImportAsset<'_>]) -> (Vec<AssetInfo>, Vec<Vec<u8>>) {
    assets.iter().map(|a| (
        AssetInfo { id: a.id.clone(), name: a.name.clone(), media_type: a.media_type.to_owned(), size: a.bytes.len() as i64 },
        a.bytes.to_vec(),
    )).unzip()
}

pub(super) fn pictures(images: &[NewImage], ids: &[String]) -> (Vec<Picture>, Vec<Vec<u8>>) {
    let named = images.iter().zip(ids).map(|(i, id)| Picture { id: id.clone(), name: i.name.clone() }).collect();
    (named, images.iter().flat_map(|i| [i.png.clone(), i.thumbnail.clone()]).collect())
}

impl Db {
    /// Keeps every edit made from here on for [`Db::take_edits`].
    pub fn record_edits(&mut self) {
        self.outbox = Outbox(Some(RefCell::default()));
    }

    pub fn take_edits(&self) -> Vec<Outgoing> {
        self.outbox.0.as_ref().map(RefCell::take).unwrap_or_default()
    }

    /// Runs `work` without keeping what it changes as edits.
    pub fn unrecorded<T>(&self, work: impl FnOnce(&Self) -> T) -> T {
        let kept = self.take_edits();
        let out = work(self);
        if let Some(sent) = &self.outbox.0 { sent.replace(kept); }
        out
    }

    /// Applies an edit made elsewhere to the design as it is now.
    pub fn apply_edit(&self, design: &str, edit: &Edit, files: &[Vec<u8>], author: &str) -> Result<(), DbError> {
        let none = || if files.is_empty() { Ok(()) } else { Err(missing()) };
        match edit {
            Edit::Canvas { transaction, assets } => {
                if files.len() != assets.len() { return Err(missing()); }
                let assets = assets.iter().zip(files).map(|(a, bytes)| import(a, bytes)).collect::<Result<Vec<_>, _>>()?;
                for _ in 0..TRIES {
                    let revision = self.live_design_revision(design)?.ok_or_else(|| DbError::NotFound { design: design.into() })?;
                    let applied = if assets.is_empty() {
                        self.apply(design, revision, transaction, author)?
                    } else {
                        self.apply_import_as(design, revision, transaction, author, &assets)?
                    };
                    if !matches!(applied, Applied::Stale { .. }) { return Ok(()); }
                }
                Err(DbError::Invalid("The design kept changing while this edit was saved. Try it again.".into()))
            }
            Edit::AddAsset { asset } => {
                let [bytes] = files else { return Err(missing()) };
                let asset = import(asset, bytes)?;
                if self.asset_owner(asset.id())?.is_some_and(|owner| owner.as_deref() == Some(design)) { return Ok(()); }
                self.add_asset(Some(design), asset.id(), &asset.name, asset.media_type, asset.bytes)
            }
            Edit::DeleteAsset { id } => {
                none()?;
                match self.asset_owner(id)? {
                    Some(owner) if owner.as_deref() == Some(design) => self.delete_asset(id),
                    Some(_) => Err(DbError::Invalid("This picture is shared with other designs. Delete it in Sheet on the desktop.".into())),
                    None => Ok(()),
                }
            }
            Edit::Rename { name } => {
                none()?;
                let name = name.trim();
                if name.is_empty() || name.chars().count() > 200 || name.chars().any(char::is_control) {
                    return Err(DbError::Invalid("A design needs a name of 1 to 200 characters.".into()));
                }
                self.rename(design, name)
            }
            Edit::Grids { frame, grids } => {
                none()?;
                self.set_frame_grids(design, frame, grids)
            }
            Edit::Comment { id, message, anchor, label, body, markup, pictures } => {
                if !valid_id(id) || !valid_id(message) || !pictures.iter().all(|p| valid_id(&p.id)) { return Err(missing()); }
                if self.comment(design, id).is_ok() { return Ok(()); }
                anchor.validate(&self.current_design(design)?.1)?;
                let new = NewComment { anchor: anchor.clone(), label, body, author, markup: markup.clone(), assign: None };
                let (images, ids) = images(pictures, files)?;
                self.add_comment(design, (id, message), new, &images, &ids).map(|_| ())
            }
            Edit::Reply { thread, message, body, pictures } => {
                if !valid_id(message) || !pictures.iter().all(|p| valid_id(&p.id)) { return Err(missing()); }
                if self.comment(design, thread)?.messages.iter().any(|m| &m.id == message) { return Ok(()); }
                let (images, ids) = images(pictures, files)?;
                self.add_reply(design, thread, message, author, body, &images, &ids).map(|_| ())
            }
            Edit::Resolve { thread, resolved } => {
                none()?;
                self.set_comment_resolved(design, thread, *resolved)
            }
            Edit::DeleteComment { thread } => {
                none()?;
                self.delete_comment(design, thread)
            }
        }
    }

    /// The design an asset belongs to, inside `Some` when the asset exists.
    fn asset_owner(&self, id: &str) -> Result<Option<Option<String>>, DbError> {
        self.conn.query_row("SELECT design_id FROM asset WHERE id = ?1 AND user_id = ?2", params![id, LOCAL_USER], |r| r.get(0))
            .optional().map_err(sql("find asset"))
    }

    /// What an editor needs besides the document. Pictures and assets are named, not included.
    pub fn beside(&self, design: &str) -> Result<Beside, DbError> {
        let mut pictures = self.conn.prepare_cached(
            "SELECT id, name, width, height FROM comment_image WHERE user_id = ?1 AND message_id = ?2 ORDER BY rowid",
        ).map_err(sql("read comment pictures"))?;
        let mut agreed = self.conn.prepare_cached(
            "SELECT author FROM comment_reaction WHERE user_id = ?1 AND message_id = ?2 ORDER BY rowid",
        ).map_err(sql("read comment reactions"))?;
        let mut messages = self.conn.prepare_cached(
            "SELECT id, author, body, created_at, edited_at FROM comment_message WHERE user_id = ?1 AND thread_id = ?2 ORDER BY created_at, rowid",
        ).map_err(sql("read comment messages"))?;
        let threads = self.conn.prepare_cached(
            "SELECT id, anchor, label, status, markup, created_at, updated_at FROM comment_thread
             WHERE user_id = ?1 AND design_id = ?2 ORDER BY created_at, rowid",
        ).and_then(|mut stmt| stmt.query_map(params![LOCAL_USER, design], |r| {
            let id: String = r.get(0)?;
            let messages = messages.query_map(params![LOCAL_USER, id], |m| {
                let id: String = m.get(0)?;
                Ok(Said {
                    agreements: agreed.query_map(params![LOCAL_USER, id], |a| a.get(0))?.collect::<Result<_, _>>()?,
                    pictures: pictures.query_map(params![LOCAL_USER, id], |p| Ok((p.get(0)?, p.get(1)?, p.get(2)?, p.get(3)?)))?.collect::<Result<_, _>>()?,
                    id, author: m.get(1)?, body: m.get(2)?, created_at: m.get(3)?, edited_at: m.get(4)?,
                })
            })?.collect::<Result<_, _>>()?;
            Ok(Thread { id, anchor: r.get(1)?, label: r.get(2)?, status: r.get(3)?, markup: r.get(4)?, created_at: r.get(5)?, updated_at: r.get(6)?, messages })
        })?.collect::<Result<_, _>>()).map_err(sql("read comments"))?;
        let assets = self.assets(AssetScope::Design(design))?.into_iter()
            .map(|(id, name, media_type, size)| AssetInfo { id, name, media_type, size }).collect();
        Ok(Beside { threads, grids: self.frame_grids(design)?, assets })
    }

    /// Starts the copy of a design, under the owner's id for it.
    pub fn seed(&self, design: &str, doc: &Document) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT INTO design (id, user_id, name, shapes, pages, canvas_version, canvas_document, revision, created_at, updated_at) VALUES (?1, ?2, ?3, '[]', '[]', 3, ?4, 0, ?5, ?5)",
            params![design, LOCAL_USER, doc.name, doc.to_json(), crate::now_ms()],
        ).map_err(sql("open the shared design"))?;
        self.signal_if_committed();
        Ok(())
    }

    /// Replaces the copy with `doc`. False when it already says the same.
    pub fn take_document(&self, design: &str, mut doc: Document) -> Result<bool, DbError> {
        let (head, current) = self.current_design(design)?;
        // Each copy stamps its own time on an edit.
        doc.metadata.updated_at = current.metadata.updated_at;
        doc.id.clone_from(&current.id);
        if head.name != doc.name {
            self.conn.execute("UPDATE design SET name = ?1 WHERE id = ?2 AND user_id = ?3", params![doc.name, design, LOCAL_USER])
                .map_err(sql("rename design"))?;
            self.release_snapshots(design);
            self.signal_if_committed();
        }
        if *current == doc { return Ok(false); }
        let revision = self.save(design, &doc, head.revision)?;
        self.shared.remember(design, revision, Arc::new(doc));
        Ok(true)
    }

    /// Replaces the copy's comments, grids and asset list. Bytes it already has are kept.
    pub fn take_beside(&self, design: &str, beside: &Beside) -> Result<(), DbError> {
        let write = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(sql("begin update"))?;
        let mut drawn: HashMap<String, (Vec<u8>, Vec<u8>)> = self.conn.prepare("SELECT id, png, thumbnail FROM comment_image WHERE length(png) > 0")
            .and_then(|mut stmt| stmt.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?.collect())
            .map_err(sql("keep comment pictures"))?;
        let run = |statement: &str, values: &[&dyn rusqlite::ToSql]| {
            write.prepare_cached(statement).and_then(|mut stmt| stmt.execute(values)).map(|_| ()).map_err(sql("update the shared design"))
        };
        run("DELETE FROM comment_thread WHERE design_id = ?1", &[&design])?;
        for t in &beside.threads {
            run("INSERT INTO comment_thread (id, design_id, user_id, anchor, label, status, markup, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                &[&t.id, &design, &LOCAL_USER, &t.anchor, &t.label, &t.status, &t.markup, &t.created_at, &t.updated_at])?;
            for m in &t.messages {
                run("INSERT INTO comment_message (id, thread_id, user_id, author, body, created_at, edited_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    &[&m.id, &t.id, &LOCAL_USER, &m.author, &m.body, &m.created_at, &m.edited_at])?;
                for author in &m.agreements {
                    run("INSERT OR IGNORE INTO comment_reaction VALUES (?1, ?2, ?3)", &[&m.id, &LOCAL_USER, author])?;
                }
                for (id, name, width, height) in &m.pictures {
                    let (png, thumbnail) = drawn.remove(id).unwrap_or_default();
                    run("INSERT INTO comment_image (id, message_id, user_id, name, width, height, png, thumbnail) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        &[id, &m.id, &LOCAL_USER, name, width, height, &png, &thumbnail])?;
                }
            }
        }
        run("DELETE FROM design_frame_grids WHERE design_id = ?1", &[&design])?;
        for (frame, grids) in &beside.grids { self.set_frame_grids(design, frame, grids)?; }
        let listed: HashSet<&str> = beside.assets.iter().map(|a| a.id.as_str()).collect();
        let held = self.assets(AssetScope::All)?;
        for (id, ..) in held.iter().filter(|(id, ..)| !listed.contains(id.as_str())) {
            run("DELETE FROM asset WHERE id = ?1", &[id])?;
        }
        let held: HashSet<&str> = held.iter().map(|(id, ..)| id.as_str()).collect();
        // Listed newest first, which the copy keeps by the time it gives each.
        let newest = crate::now_ms();
        for (age, a) in beside.assets.iter().enumerate().filter(|(_, a)| !held.contains(a.id.as_str())) {
            run("INSERT INTO asset (id, user_id, name, media_type, size, created_at, design_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                &[&a.id, &LOCAL_USER, &a.name, &a.media_type, &a.size, &(newest - age as i64), &design])?;
        }
        write.commit().map_err(sql("update the shared design"))?;
        self.signal_if_committed();
        Ok(())
    }

    /// Keeps bytes the copy asked the owner for.
    pub fn keep_picture(&self, id: &str, png: &[u8], thumbnail: &[u8]) -> Result<(), DbError> {
        self.conn.execute("UPDATE comment_image SET png = ?2, thumbnail = ?3 WHERE id = ?1", params![id, png, thumbnail])
            .map(|_| ()).map_err(sql("keep comment picture"))
    }
}

fn import<'a>(asset: &'a AssetInfo, bytes: &'a [u8]) -> Result<ImportAsset<'a>, DbError> {
    if !valid_id(&asset.id) || !asset.id.starts_with("asset_") { return Err(missing()); }
    Ok(ImportAsset { id: asset.id.clone(), name: asset.name.clone(), media_type: &asset.media_type, bytes })
}
