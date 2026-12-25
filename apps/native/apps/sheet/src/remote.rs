//! Editing a design that lives on the desktop, from its web version.
//!
//! The page has its own copy of each open design, in a database like any other, so the editor works
//! on it as it does on the desktop and an edit shows at once. Each edit is also sent to the owner,
//! one at a time and in order. What the owner has is the truth: the copy is always that state with
//! the edits it doesn't have yet applied on top.

use std::collections::VecDeque;

use sheet_db::remote::{Beside, Edit, Outgoing};
use sheet_db::{Db, DbError};
use sheet_model::Document;
use sheet_model::guest::{Guest, Update};

/// Comments made here are the user's own, as in their own library.
const ME: &str = "user";

struct Waiting {
    out: Outgoing,
    /// The first of the owner's states that has it, once they answered.
    turn: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Line {
    #[default]
    Opening,
    Live,
    Reconnecting,
}

/// How the owner answered an edit.
pub enum Answer {
    Saved(u64),
    Queued,
    Full,
    Refused(String),
    /// Nobody answered, so it is sent again. Edits carry ids, and one that did arrive isn't
    /// applied twice.
    Lost,
}

/// A design as a browser keeps it between visits.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Kept {
    pub document: Box<Document>,
    #[serde(default)]
    pub beside: Beside,
}

/// Applies an edit the owner's state doesn't have yet. One that no longer fits is left for the owner to refuse.
fn overlay(doc: &mut Document, edit: &Edit) {
    match edit {
        Edit::Canvas { transaction, .. } => if let Ok(applied) = doc.apply(transaction) { *doc = applied.document; },
        Edit::Rename { name } => doc.name.clone_from(name),
        _ => {}
    }
}

#[derive(Default)]
pub struct Remote {
    pub design: String,
    pub line: Line,
    pub guests: Vec<Guest>,
    pub you: String,
    pub cloud: bool,
    pub conflict: bool,
    pub full: bool,
    durable: Vec<Outgoing>,
    base: Option<Box<Document>>,
    beside: Beside,
    beside_moved: bool,
    turn: u64,
    waiting: VecDeque<Waiting>,
    sending: bool,
    /// States that came while an edit was on its way. Whether they have it isn't known until the
    /// answer comes.
    held: Vec<(Vec<Update>, Option<Vec<Outgoing>>)>,
}

impl Remote {
    pub fn new(design: String) -> Self {
        Self { design, ..Self::default() }
    }

    /// A design made here, which the owner hasn't heard of yet.
    pub fn made(document: Document) -> Self {
        Self { design: document.id.clone(), base: Some(Box::new(document)), ..Self::default() }
    }

    /// Shows the design as this browser last had it until the owner's state comes.
    pub fn recall(&mut self, db: &Db, kept: Kept) -> Result<(), DbError> {
        if self.open() { return Ok(()); }
        self.base = Some(kept.document);
        self.beside = kept.beside;
        self.beside_moved = true;
        self.show(db, Vec::new())
    }

    /// What to keep of a design fetched before it is opened.
    pub fn preview(&mut self, updates: Vec<Update>, edits: Vec<Outgoing>) -> Option<Kept> {
        for update in updates { self.take(update).ok()?; }
        self.durable = edits;
        self.kept()
    }

    /// Moves the owner's state on by one update.
    fn take(&mut self, update: Update) -> Result<(), DbError> {
        if let Some(turn) = update.turn { self.turn = turn; }
        if let Some(document) = update.document {
            self.base = Some(document);
        } else if let Some(change) = update.change && let Some(base) = &mut self.base {
            change.apply(base);
        }
        if let Some(beside) = update.beside {
            self.beside = serde_json::from_value(beside)
                .map_err(|_| DbError::Invalid("Sheet sent comments this page can't read. Reload it to reconnect.".into()))?;
            self.beside_moved = true;
        }
        Ok(())
    }

    /// What to keep for the next visit: what the owner or the cloud has, without edits only this page knows.
    pub fn kept(&self) -> Option<Kept> {
        let mut document = self.base.clone()?;
        for out in &self.durable { overlay(&mut document, &out.edit); }
        Some(Kept { document, beside: self.beside.clone() })
    }

    pub fn open(&self) -> bool { self.base.is_some() }

    /// Edits the owner doesn't have yet.
    pub fn unsaved(&self) -> usize {
        self.waiting.iter().filter(|w| w.turn.is_none()).count()
    }

    fn collect(&mut self, db: &Db) {
        self.waiting.extend(db.take_edits(&self.design).into_iter().map(|out| Waiting { out, turn: None }));
    }

    /// The next edit to send, unless one is still on its way.
    pub fn next(&mut self, db: &Db) -> Option<Outgoing> {
        self.collect(db);
        if self.sending || self.line != Line::Live { return None; }
        let next = self.waiting.iter().find(|w| w.turn.is_none())?.out.clone();
        self.sending = true;
        Some(next)
    }

    /// Takes the owner's answer to the edit [`Remote::next`] gave. Returns what to tell the user.
    pub fn answered(&mut self, db: &Db, answer: Answer) -> Result<Option<String>, DbError> {
        self.sending = false;
        let sent = self.waiting.iter().position(|w| w.turn.is_none());
        let mut refused = None;
        // The state that has this edit can have come before the answer, when it was sent twice.
        let mut seen = false;
        self.full = matches!(answer, Answer::Full);
        match (answer, sent) {
            (Answer::Queued, Some(i)) => {
                self.cloud = true;
                if let Some(waiting) = self.waiting.remove(i) { self.durable.push(waiting.out); }
            }
            (Answer::Saved(turn), Some(i)) => {
                self.waiting[i].turn = Some(turn);
                seen = turn <= self.turn;
            }
            (Answer::Refused(reason), Some(i)) => {
                self.waiting.remove(i);
                self.beside_moved = true;
                refused = Some(reason);
            }
            _ => {}
        }
        let held = std::mem::take(&mut self.held);
        if !held.is_empty() || refused.is_some() || seen { self.show(db, held)?; }
        Ok(refused)
    }

    /// Takes states from the owner, oldest first.
    pub fn receive(&mut self, db: &Db, updates: Vec<Update>) -> Result<(), DbError> {
        self.receive_snapshot(db, updates, None)
    }

    pub fn receive_snapshot(&mut self, db: &Db, updates: Vec<Update>, edits: Option<Vec<Outgoing>>) -> Result<(), DbError> {
        // Part of an answer is not one yet, and edits wait for the owner's.
        if !updates.is_empty() { self.line = Line::Live; }
        for update in &updates {
            if let Some(guests) = &update.guests { self.guests.clone_from(guests); }
            if let Some(you) = &update.you { self.you.clone_from(you); }
        }
        if self.sending {
            self.held.push((updates, edits));
            return Ok(());
        }
        self.show(db, vec![(updates, edits)])
    }

    fn show(&mut self, db: &Db, batches: Vec<(Vec<Update>, Option<Vec<Outgoing>>)>) -> Result<(), DbError> {
        self.collect(db);
        let mut updates = Vec::new();
        for (batch, edits) in batches {
            if batch.iter().any(|u| u.document.is_some()) {
                self.cloud = edits.is_some();
                if let Some(mut edits) = edits {
                    let ids: std::collections::HashSet<_> = edits.iter().map(|out| out.id.clone()).collect();
                    self.waiting.retain(|w| !ids.contains(&w.out.id));
                    edits.extend(self.durable.drain(..).filter(|out| !ids.contains(&out.id)));
                    self.durable = edits;
                    if self.unsaved() == 0 { self.full = false; }
                } else {
                    self.durable.clear();
                }
            }
            updates.extend(batch);
        }
        for update in updates { self.take(update)?; }
        let Some(base) = &self.base else { return Ok(()) };
        let turn = self.turn;
        self.waiting.retain(|w| {
            let waits = w.turn.is_none_or(|t| t > turn);
            // The owner can have changed what it set since, and then only their state is right.
            self.beside_moved |= !waits && match &w.out.edit {
                Edit::Rename { .. } => false,
                Edit::Canvas { assets, .. } => !assets.is_empty(),
                _ => true,
            };
            waits
        });
        let mut doc = Document::clone(base);
        let edits = self.durable.iter().chain(self.waiting.iter().map(|w| &w.out));
        for out in edits.clone() { overlay(&mut doc, &out.edit); }
        db.unrecorded(|db| {
            if db.revision(&self.design)?.is_none() {
                doc.id.clone_from(&self.design);
                db.seed(&self.design, &doc)?;
            } else {
                db.take_document(&self.design, doc)?;
            }
            if std::mem::take(&mut self.beside_moved) {
                db.take_beside(&self.design, &self.beside)?;
                for Outgoing { edit, files, .. } in edits {
                    let replayed = match edit {
                        Edit::Rename { .. } => Ok(()),
                        Edit::Canvas { assets, .. } => assets.iter().zip(files).try_for_each(|(asset, bytes)| {
                            db.apply_edit(&self.design, &Edit::AddAsset { asset: asset.clone() }, std::slice::from_ref(bytes), ME)
                        }),
                        edit => db.apply_edit(&self.design, edit, files, ME),
                    };
                    if let Err(error) = replayed { eprintln!("Sheet left an edit to the owner ({error})."); }
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
#[path = "remote/tests.rs"]
mod tests;
