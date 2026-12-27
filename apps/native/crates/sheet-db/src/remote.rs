//! Editing a design from a page elsewhere. The page keeps a copy of one design in memory, and
//! every edit made to that copy is also an [`Edit`] the owner's library applies for itself.
//! The library decides what a design is; the copy starts over from each state it sends.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sheet_model::{Document, Transaction, assets};

use crate::comments::{Anchor, Markup, NewComment, NewImage};
use crate::frame_grids::{Grid, GridKind};
use crate::{Applied, AssetScope, Db, DbError, DesignHead, ImportAsset, LOCAL_USER, sql};

/// How often an edit is tried on a design that others keep changing.
const TRIES: usize = 16;
/// More than the pictures of a large import.
const MAX_FILES: usize = 4096;
/// How long an edit's id is kept, far longer than a page waits to send it again.
const RECEIPT_MS: i64 = 30 * 24 * 60 * 60 * 1000;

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

/// Only edits need to distinguish a missing pattern (legacy browser) from an
/// explicit switch to squares. Snapshots and SQLite always contain ordinary grids.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct GridEdit {
    grid: Grid,
    #[serde(skip)]
    legacy: bool,
}

impl From<Grid> for GridEdit {
    fn from(grid: Grid) -> Self { Self { grid, legacy: false } }
}

impl<'de> Deserialize<'de> for GridEdit {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let row = serde_json::Value::deserialize(from)?;
        let legacy = row.get("kind").is_none();
        let grid = serde_json::from_value(row).map_err(serde::de::Error::custom)?;
        Ok(Self { grid, legacy })
    }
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
    Grids { frame: String, grids: Vec<GridEdit> },
    /// Followed by each picture and then its thumbnail.
    Comment { id: String, message: String, anchor: Anchor, label: String, body: String, #[serde(default)] markup: Vec<Markup>, #[serde(default)] pictures: Vec<Picture>, #[serde(default)] assign: Option<String> },
    /// Followed by each picture and then its thumbnail.
    Reply { thread: String, message: String, body: String, #[serde(default)] pictures: Vec<Picture> },
    Resolve { thread: String, resolved: bool },
    DeleteComment { thread: String },
    /// Gives comments to an agent.
    Assign { threads: Vec<String>, agent: String },
}

/// An edit with the bytes that travel beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Outgoing {
    /// The same each time it is sent, so the owner applies it once.
    pub id: String,
    pub edit: Edit,
    pub files: Vec<Vec<u8>>,
}

#[derive(Serialize, Deserialize)]
struct Head {
    id: String,
    edit: Edit,
    #[serde(deserialize_with = "lengths")]
    files: Vec<usize>,
}

/// Stops reading at [`MAX_FILES`], before a long list takes the owner's memory.
fn lengths<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<usize>, D::Error> {
    struct Lengths;
    impl<'de> serde::de::Visitor<'de> for Lengths {
        type Value = Vec<usize>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "up to {MAX_FILES} file sizes") }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(len) = seq.next_element()? {
                if out.len() == MAX_FILES { return Err(serde::de::Error::invalid_length(MAX_FILES + 1, &self)); }
                out.push(len);
            }
            Ok(out)
        }
    }
    from.deserialize_seq(Lengths)
}

impl Edit {
    /// How many files travel with this edit.
    fn files(&self) -> usize {
        match self {
            Edit::Canvas { assets, .. } => assets.len(),
            Edit::AddAsset { .. } => 1,
            Edit::Comment { pictures, .. } | Edit::Reply { pictures, .. } => pictures.len() * 2,
            Edit::DeleteAsset { .. } | Edit::Rename { .. } | Edit::Grids { .. } | Edit::Resolve { .. } | Edit::DeleteComment { .. } | Edit::Assign { .. } => 0,
        }
    }
}

impl Outgoing {
    pub fn new(edit: Edit, files: Vec<Vec<u8>>) -> Self {
        Self { id: sheet_model::new_id("edit"), edit, files }
    }

    /// A line of JSON, then the files one after another.
    pub fn encode(&self) -> Result<Vec<u8>, DbError> {
        let head = Head { id: self.id.clone(), edit: self.edit.clone(), files: self.files.iter().map(Vec::len).collect() };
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
        if head.files.len() > head.edit.files() { return Err(unreadable()); }
        let mut files = Vec::with_capacity(head.files.len());
        for len in head.files {
            let (file, after) = rest.split_at_checked(len).ok_or_else(unreadable)?;
            files.push(file.to_vec());
            rest = after;
        }
        if !rest.is_empty() { return Err(unreadable()); }
        Ok(Self { id: head.id, edit: head.edit, files })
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

fn missing() -> DbError {
    DbError::Invalid("This edit came without its files. Try it again.".into())
}

fn merge_legacy_grids(previous: &[Grid], grids: &[GridEdit]) -> Result<Vec<Grid>, DbError> {
    let mut rows: Vec<_> = grids.iter().map(|g| g.grid).collect();
    if !grids.iter().any(|g| g.legacy) {
        return Ok(rows);
    }
    let apply = |row: Grid, old: Grid, legacy: bool| {
        if legacy {
            Grid { spacing: row.spacing, rgb: row.rgb, opacity: row.opacity, visible: row.visible, ..old }
        } else {
            row
        }
    };
    if rows.len() >= previous.len() {
        for (i, row) in rows.iter_mut().enumerate().take(previous.len()) {
            *row = apply(*row, previous[i], grids[i].legacy);
        }
        return Ok(rows);
    }
    let all_squares = previous.iter().all(|g| g.kind == GridKind::Grid);
    let fallback = |rows| {
        if all_squares {
            Ok(rows)
        } else {
            Err(DbError::Invalid("Update the paired browser before editing frames with column or row grids.".into()))
        }
    };
    let same = |row: &Grid, old: &Grid, with_visible: bool| {
        (old.spacing, old.rgb, old.opacity) == (row.spacing, row.rgb, row.opacity)
            && (!with_visible || old.visible == row.visible)
    };
    let align = |with_visible: bool| {
        #[allow(clippy::too_many_arguments)]
        fn walk(
            prev: &[Grid], grids: &[GridEdit], pi: usize, ri: usize,
            with_visible: bool,
            same: &impl Fn(&Grid, &Grid, bool) -> bool,
            apply: &impl Fn(Grid, Grid, bool) -> Grid,
            cur: &mut Vec<Grid>,
            best: &mut Option<Vec<Grid>>,
            ambiguous: &mut bool,
        ) {
            if *ambiguous { return; }
            if ri == grids.len() {
                match best {
                    None => *best = Some(cur.clone()),
                    Some(found) if found != cur => *ambiguous = true,
                    Some(_) => {}
                }
                return;
            }
            let remaining = grids.len() - ri;
            for j in pi..=prev.len() - remaining {
                if same(&grids[ri].grid, &prev[j], with_visible) {
                    cur.push(apply(grids[ri].grid, prev[j], grids[ri].legacy));
                    walk(prev, grids, j + 1, ri + 1, with_visible, same, apply, cur, best, ambiguous);
                    cur.pop();
                    if *ambiguous { return; }
                }
            }
        }
        let mut best = None;
        let mut ambiguous = false;
        let mut cur = Vec::with_capacity(grids.len());
        walk(previous, grids, 0, 0, with_visible, &same, &apply, &mut cur, &mut best, &mut ambiguous);
        (best, ambiguous)
    };
    let (four, four_amb) = align(true);
    if four_amb { return fallback(rows); }
    if let Some(matched) = four { return Ok(matched); }
    let (three, three_amb) = align(false);
    if three_amb { return fallback(rows); }
    three.map_or_else(|| fallback(rows), Ok)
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

/// A UI kit the owner added, and when it was last saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KitHead {
    pub id: String,
    pub at: u64,
}

/// The owner's library as a page is told of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Library {
    pub designs: Vec<DesignHead>,
    #[serde(default)]
    pub public: Vec<String>,
    pub accent: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub kits: Vec<KitHead>,
}

/// What makes a database a page's copy: the edits it owes the owner, by design, and the list of
/// everything the owner has.
#[derive(Default)]
pub(super) struct Outbox(Option<Copied>);

#[derive(Default)]
struct Copied {
    edits: RefCell<Vec<(String, Outgoing)>>,
    listed: RefCell<Vec<DesignHead>>,
    public: RefCell<HashSet<String>>,
}

impl Outbox {
    pub(super) fn public(&self, id: &str) -> Option<bool> {
        self.0.as_ref().map(|copy| copy.public.borrow().contains(id))
    }

    pub(super) fn push(&self, design: &str, edit: impl FnOnce() -> Outgoing) {
        if let Some(copy) = &self.0 && let Ok(mut edits) = copy.edits.try_borrow_mut() { edits.push((design.to_owned(), edit())); }
    }

    pub(super) fn listed(&self) -> Option<Vec<DesignHead>> {
        self.0.as_ref().map(|copy| copy.listed.borrow().clone())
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

/// Whether a design names this picture address or path as it is.
fn named(conn: &Connection, src: &str, except: Option<&str>) -> rusqlite::Result<bool> {
    let quoted = serde_json::Value::from(src).to_string();
    let mut found = conn.prepare("SELECT canvas_document FROM design WHERE id IS NOT ?2 AND instr(canvas_document, ?1)")?;
    let mut rows = found.query((&quoted[1..quoted.len() - 1], except))?;
    while let Some(row) = rows.next()? {
        if Document::parse(row.get::<_, String>(0)?).is_ok_and(|doc| assets::outside(&doc).contains(src)) { return Ok(true); }
    }
    Ok(false)
}

impl Db {
    /// Keeps every edit made from here on for [`Db::take_edits`].
    pub fn record_edits(&mut self) {
        self.outbox = Outbox(Some(Copied::default()));
    }

    /// The edits made to `design` since they were last taken, oldest first.
    pub fn take_edits(&self, design: &str) -> Vec<Outgoing> {
        let Some(copy) = &self.outbox.0 else { return Vec::new() };
        copy.edits.borrow_mut().extract_if(.., |(of, _)| of == design).map(|(_, out)| out).collect()
    }

    /// Lists `designs` from here on, whichever of them this copy holds.
    pub fn take_list(&self, designs: Vec<DesignHead>) {
        let Some(copy) = &self.outbox.0 else { return };
        copy.listed.replace(designs);
        self.shared.signal();
    }

    /// The owner's design `design`, as last listed.
    pub fn listed(&self, design: &str) -> Option<DesignHead> {
        self.outbox.0.as_ref()?.listed.borrow().iter().find(|d| d.id == design).cloned()
    }

    pub fn take_public(&self, ids: Vec<String>) {
        if let Some(copy) = &self.outbox.0 { copy.public.replace(ids.into_iter().collect()); }
    }

    /// Forgets the copy of a design the owner deleted.
    pub fn drop_copy(&self, design: &str) -> Result<(), DbError> {
        self.take_edits(design);
        self.conn.execute("DELETE FROM design WHERE id = ?1", [design]).map_err(sql("close the design"))?;
        self.release_snapshots(design);
        Ok(())
    }

    /// Runs `work` without keeping what it changes as edits.
    pub fn unrecorded<T>(&self, work: impl FnOnce(&Self) -> T) -> T {
        let kept = self.outbox.0.as_ref().map(|copy| copy.edits.take());
        let out = work(self);
        if let (Some(copy), Some(kept)) = (&self.outbox.0, kept) { copy.edits.replace(kept); }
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
                if self.asset_owner(id)?.is_none() { return Ok(()); }
                let deleted = self.delete_asset_if(id, |db| Ok(db.asset_owner(id)?.flatten().as_deref() == Some(design) && db.designs_using(id, design)?.is_empty()))?;
                if deleted { Ok(()) } else {
                    Err(DbError::Invalid("This picture is shared with other designs. Delete it in Sheet on the desktop.".into()))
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
                let rows = if grids.iter().any(|g| g.legacy) {
                    let previous = self.frame_grids(design)?.remove(frame).unwrap_or_default();
                    merge_legacy_grids(&previous, grids)?
                } else {
                    grids.iter().map(|g| g.grid).collect()
                };
                self.set_frame_grids(design, frame, &rows)
            }
            Edit::Comment { id, message, anchor, label, body, markup, pictures, assign } => {
                if !valid_id(id) || !valid_id(message) || !pictures.iter().all(|p| valid_id(&p.id)) { return Err(missing()); }
                if self.comment(design, id).is_ok() { return Ok(()); }
                anchor.validate(&self.current_design(design)?.1)?;
                let new = NewComment { anchor: anchor.clone(), label, body, author, markup: markup.clone(), assign: assign.as_deref() };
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
            Edit::Assign { threads, agent } => {
                none()?;
                self.assign_each(design, &threads.iter().map(String::as_str).collect::<Vec<_>>(), agent)
            }
        }
    }

    /// Applies an edit a page sent, once however often it arrives.
    pub fn apply_outgoing(&self, design: &str, out: &Outgoing, author: &str) -> Result<(), DbError> {
        if !valid_id(&out.id) { return Err(missing()); }
        match &out.edit {
            Edit::Canvas { transaction, assets } => {
                if out.files.len() != assets.len() { return Err(missing()); }
                let assets = assets.iter().zip(&out.files).map(|(a, bytes)| import(a, bytes)).collect::<Result<Vec<_>, _>>()?;
                for _ in 0..TRIES {
                    if self.duplicate_revision(design, transaction)?.is_some() { return Ok(()); }
                    let (revision, doc) = self.live_document(design)?;
                    let noted = self.check_sources(design, &doc, transaction)?;
                    let applied = if assets.is_empty() {
                        self.apply(design, revision, transaction, author)
                    } else {
                        self.apply_import_as(design, revision, transaction, author, &assets)
                    };
                    if !matches!(applied, Ok(Applied::Applied { .. })) {
                        for src in noted {
                            self.conn.execute("DELETE FROM guest_source WHERE src = ?1", [src]).map_err(sql("forget a guest's picture"))?;
                        }
                    }
                    let applied = applied?;
                    if !matches!(applied, Applied::Stale { .. }) { return Ok(()); }
                }
                Err(DbError::Invalid("The design kept changing while this edit was saved. Try it again.".into()))
            }
            // Its files go as it does, outside any transaction, so it is noted once it is done.
            Edit::DeleteAsset { .. } => {
                if self.live_design_revision(design)?.is_none() { return Err(DbError::NotFound { design: design.into() }); }
                let done: bool = self.conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM guest_edit WHERE design_id = ?1 AND user_id = ?2 AND edit_id = ?3)", params![design, LOCAL_USER, out.id], |r| r.get(0),
                ).map_err(sql("find a guest's edit"))?;
                if done { return Ok(()); }
                self.apply_edit(design, &out.edit, &out.files, author)?;
                self.conn.execute("INSERT OR IGNORE INTO guest_edit (design_id, user_id, edit_id, created_at) VALUES (?1, ?2, ?3, ?4)", params![design, LOCAL_USER, out.id, crate::now_ms()])
                    .map(|_| ()).map_err(sql("note a guest's edit"))
            }
            edit => {
                if self.live_design_revision(design)?.is_none() { return Err(DbError::NotFound { design: design.into() }); }
                let write = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(sql("begin a guest's edit"))?;
                let now = crate::now_ms();
                let first = write.execute("INSERT OR IGNORE INTO guest_edit (design_id, user_id, edit_id, created_at) VALUES (?1, ?2, ?3, ?4)", params![design, LOCAL_USER, out.id, now])
                    .map_err(sql("note a guest's edit"))?;
                if first == 0 { return Ok(()); }
                self.apply_edit(design, edit, &out.files, author)?;
                write.execute("DELETE FROM guest_edit WHERE created_at < ?1", [now - RECEIPT_MS]).map_err(sql("clear old guest edits"))?;
                write.commit().map_err(sql("commit a guest's edit"))?;
                if matches!(edit, Edit::Rename { .. }) { self.release_snapshots(design); }
                self.shared.signal();
                Ok(())
            }
        }
    }

    /// Notes each outside source a transaction brings, which this computer then loads only from
    /// public addresses. Ones another design already shows stay as they are. Returns what it noted.
    fn check_sources(&self, design: &str, before: &Document, transaction: &Transaction) -> Result<Vec<String>, DbError> {
        let after = Document::clone(before).apply_indexed_with_progress(transaction, &mut |_, _| {})
            .map_err(|(operation, source)| DbError::Apply { design: design.into(), operation, source })?.document;
        self.guard_sources(design, before, &after)
    }

    /// Check other designs separately so this works both before applying a guest
    /// edit and inside an import transaction after the new document was written.
    pub(super) fn guard_sources(&self, design: &str, before: &Document, after: &Document) -> Result<Vec<String>, DbError> {
        let had = assets::outside(before);
        let note = |src: &str| self.conn.execute("INSERT OR IGNORE INTO guest_source (src) VALUES (?1)", [src]).map_err(sql("note a guest's picture"));
        // Says that guests have edited designs here, whatever they brought.
        note("")?;
        let mut noted = Vec::new();
        for src in assets::outside(after).difference(&had) {
            if !named(&self.conn, src, Some(design)).map_err(sql("look for a picture"))? && note(src)? > 0 { noted.push(src.clone().into_owned()); }
        }
        Ok(noted)
    }

    /// Whether a picture address or path may be a guest's: one they brought, or one that no design
    /// names as it is, since theirs can be put together from parts. Yes when it can't be read.
    pub fn is_guest_source(path: &Path, src: &str) -> bool {
        Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .and_then(|conn| {
                conn.busy_timeout(crate::BUSY_TIMEOUT)?;
                let (edited, brought): (bool, bool) = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM guest_source), EXISTS(SELECT 1 FROM guest_source WHERE src = ?1)", [src], |r| Ok((r.get(0)?, r.get(1)?)))?;
                Ok(brought || (edited && !named(&conn, src, None)?))
            }).unwrap_or(true)
    }

    /// The design an asset belongs to, inside `Some` when the asset exists.
    pub fn asset_owner(&self, id: &str) -> Result<Option<Option<String>>, DbError> {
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
        let held = self.assets(AssetScope::Design(design))?;
        for (id, ..) in held.iter().filter(|(id, ..)| !listed.contains(id.as_str())) {
            run("DELETE FROM asset WHERE id = ?1", &[id])?;
        }
        let held: HashSet<&str> = held.iter().map(|(id, ..)| id.as_str()).collect();
        // Listed newest first, which the copy keeps by the time it gives each.
        let newest = crate::now_ms();
        for (age, a) in beside.assets.iter().enumerate().filter(|(_, a)| !held.contains(a.id.as_str())) {
            run("INSERT OR IGNORE INTO asset (id, user_id, name, media_type, size, created_at, design_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_and_outgoing_edits_round_trip_grid_patterns() {
        use crate::frame_grids::{GridAlign, GridKind};
        let mut db = Db::in_memory().expect("db");
        let id = db.create("Design").expect("design").id;
        db.record_edits();
        let grid = Grid { kind: GridKind::Columns, count: 8, margin: 24, gutter: 16, align: GridAlign::Center, ..Grid::default() };
        db.set_frame_grids(&id, "f", &[grid]).expect("write");
        let out = db.take_edits(&id).pop().expect("edit");
        let bytes = out.encode().expect("wire");
        let decoded = Outgoing::decode(&bytes).expect("read");
        assert_eq!(decoded, out);
        let beside: Beside = serde_json::from_value(serde_json::json!({"grids": {"f": [grid]}})).expect("snapshot");
        assert_eq!(beside.grids["f"], [grid]);
        assert_eq!(serde_json::to_value(beside).expect("snapshot")["grids"]["f"][0]["kind"], "columns");
        db.set_frame_grids(&id, "f", &[]).expect("clear");
        db.apply_outgoing(&id, &decoded, "browser").expect("apply");
        assert_eq!(db.frame_grids(&id).expect("read")["f"], [grid]);
    }

    #[test]
    fn legacy_grid_edits_preserve_tracks_but_an_explicit_square_replaces_them() {
        use crate::frame_grids::{GridAlign, GridKind};
        let db = Db::in_memory().expect("db");
        let id = db.create("Design").expect("design").id;
        let tracks = Grid { kind: GridKind::Rows, count: 6, gutter: 12, margin: 4, align: GridAlign::End,
            spacing: 40, rgb: 1, opacity: 20, visible: true };
        db.set_frame_grids(&id, "f", &[Grid::default(), tracks]).expect("save");
        let edit = |rows: &str| {
            let edit: Edit = serde_json::from_str(&format!(r#"{{"kind":"grids","frame":"f","grids":{rows}}}"#)).expect("edit");
            db.apply_edit(&id, &edit, &[], "browser").expect("apply");
            db.frame_grids(&id).expect("read")["f"].clone()
        };
        let hidden = Grid { visible: false, ..tracks };
        let rows = edit(r#"[{"spacing":16,"rgb":0,"opacity":30,"visible":true},{"spacing":40,"rgb":1,"opacity":20,"visible":false}]"#);
        assert_eq!(rows[0].spacing, 16);
        assert_eq!(rows[1], hidden);
        assert_eq!(edit(r#"[{"spacing":40,"rgb":1,"opacity":20,"visible":false}]"#), [hidden]);
        assert_eq!(edit(r#"[{"kind":"grid","spacing":40,"rgb":1,"opacity":20,"visible":false}]"#)[0].kind, GridKind::Grid);
        // Deleting a visible Columns row while a hidden Rows row shares spacing/colour/opacity keeps Rows.
        let cols = Grid { kind: GridKind::Columns, count: 12, gutter: 20, margin: 0, align: GridAlign::Stretch,
            spacing: 8, rgb: 0, opacity: 10, visible: true };
        let hidden_rows = Grid { kind: GridKind::Rows, count: 6, visible: false, ..cols };
        db.set_frame_grids(&id, "f", &[cols, hidden_rows]).expect("save two");
        assert_eq!(edit(r#"[{"spacing":8,"rgb":0,"opacity":10,"visible":false}]"#), [hidden_rows]);
        // A stale legacy browser deleting a third row preserves both A and B in sequence instead of skipping A.
        let square = Grid { spacing: 16, rgb: 0x4d6bfa, opacity: 10, visible: true, ..Grid::default() };
        db.set_frame_grids(&id, "f", &[cols, hidden_rows, square]).expect("save three");
        assert_eq!(
            edit(r#"[{"spacing":8,"rgb":0,"opacity":10,"visible":false},{"spacing":8,"rgb":0,"opacity":10,"visible":false}]"#),
            [Grid { visible: false, ..cols }, hidden_rows]
        );
        // Deleting one of two rows with identical legacy fields but different tracks is rejected instead of guessing.
        let visible_rows = Grid { visible: true, ..hidden_rows };
        db.set_frame_grids(&id, "f", &[cols, visible_rows]).expect("save ambiguous");
        let try_edit = |rows: &str| {
            let edit: Edit = serde_json::from_str(&format!(r#"{{"kind":"grids","frame":"f","grids":{rows}}}"#)).expect("edit");
            db.apply_edit(&id, &edit, &[], "browser")
        };
        assert!(try_edit(r#"[{"spacing":8,"rgb":0,"opacity":10,"visible":true}]"#).is_err());
        assert_eq!(db.frame_grids(&id).expect("unchanged")["f"], [cols, visible_rows]);
        // A combined deletion and spacing change with tracks cannot be disambiguated and is rejected.
        assert!(try_edit(r#"[{"spacing":24,"rgb":0,"opacity":10,"visible":true}]"#).is_err());
        assert_eq!(db.frame_grids(&id).expect("still unchanged")["f"], [cols, visible_rows]);
        // A legacy visibility toggle or deletion on a square grid preserves remembered non-default track settings.
        let remembered = Grid { kind: GridKind::Grid, count: 8, gutter: 14, margin: 6, align: GridAlign::Center,
            spacing: 12, rgb: 0x4d6bfa, opacity: 15, visible: true };
        db.set_frame_grids(&id, "f", &[remembered]).expect("save remembered");
        assert_eq!(
            edit(r#"[{"spacing":12,"rgb":5073914,"opacity":15,"visible":false}]"#),
            [Grid { visible: false, ..remembered }]
        );
        db.set_frame_grids(&id, "f", &[Grid::default(), remembered]).expect("save two squares");
        assert_eq!(
            edit(r#"[{"spacing":12,"rgb":5073914,"opacity":15,"visible":true}]"#),
            [remembered]
        );
        // Unmatchable or ambiguous edits on square-only frames still succeed instead of rejecting.
        db.set_frame_grids(&id, "f", &[Grid::default(), remembered]).expect("save two squares again");
        assert_eq!(
            edit(r#"[{"spacing":24,"rgb":5073914,"opacity":15,"visible":true}]"#),
            [Grid { spacing: 24, rgb: 0x4d6bfa, opacity: 15, visible: true, ..Grid::default() }]
        );
        let other_remembered = Grid { gutter: 28, ..remembered };
        db.set_frame_grids(&id, "f", &[remembered, other_remembered]).expect("save ambiguous squares");
        assert_eq!(
            edit(r#"[{"spacing":12,"rgb":5073914,"opacity":15,"visible":true}]"#),
            [Grid { spacing: 12, rgb: 0x4d6bfa, opacity: 15, visible: true, ..Grid::default() }]
        );
    }

    #[test]
    fn an_edit_with_more_files_than_it_uses_is_not_read() {
        let body = |files: usize, edit: &str| format!("{{\"id\":\"edit_1\",\"edit\":{edit},\"files\":[{}]}}\n", vec!["0"; files].join(","));
        let rename = r#"{"kind":"rename","name":"A"}"#;
        assert!(Outgoing::decode(body(0, rename).as_bytes()).is_ok());
        for files in [1, MAX_FILES, MAX_FILES + 1] {
            assert!(Outgoing::decode(body(files, rename).as_bytes()).is_err(), "{files}");
        }
    }
}
