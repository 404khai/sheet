//! Native review for links within the active Main design. All log reads,
//! comparisons and writes happen on workers with their own SQLite connections.
use crate::{
    App,
    theme::{Theme, ty},
    widgets::{label, modal, primary, secondary},
};
use rune::{El, ScrollSpec, Tx, col, row};
use sheet_db::{
    Applied, Db,
    figma::{ImportBatch, Review},
};
use sheet_model::Transaction;
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    time::Duration,
};

pub struct Dialog {
    automatic: bool,
    design: String,
    revision: i64,
    path: PathBuf,
    batches: Arc<Vec<ImportBatch>>,
    library: Option<usize>,
    kit: Option<usize>,
    excluded: BTreeSet<String>,
    phase: Phase,
    receiver: Option<Receiver<Event>>,
}

enum Phase {
    Discovering,
    Offers(Vec<(usize, usize, Review)>),
    Working(String),
    Choose,
    Ready(Review),
    Saving(usize, usize),
    Message(String),
}
enum Event {
    Discovered(Vec<ImportBatch>, Vec<(usize, usize, Review)>),
    Loaded(Vec<ImportBatch>),
    Progress(usize, usize),
    Reviewed(Review),
    Saved(Applied),
    Failed(String),
}

pub fn open(app: &mut App, tx: &mut Tx) {
    open_dialog(app, tx, None);
}

fn open_dialog(app: &mut App, tx: &mut Tx, revisions: Option<Vec<i64>>) {
    if app.figma_import.review.is_some() || app.figma_import.is_importing() {
        return;
    }
    let Some(editor) = app.editor() else {
        if let crate::Screen::Home(home) = &mut app.screen {
            home.error = Some("Open a design containing the imported files first.".into());
        }
        return;
    };
    if editor.branch.is_some() || !editor.gesture.is_idle() {
        if let Some(ed) = app.editor_mut() {
            ed.status = Some("Finish editing and open Main to review component links.".into());
        }
        return;
    }
    let Some(path) = app
        .db
        .as_ref()
        .ok()
        .and_then(Db::database_path)
        .map(PathBuf::from)
    else {
        return;
    };
    let mut dialog = Dialog {
        automatic: revisions.is_some(),
        design: editor.design.id.clone(),
        revision: editor.revision(),
        path,
        batches: Default::default(),
        library: None,
        kit: None,
        excluded: Default::default(),
        phase: if revisions.is_some() {
            Phase::Discovering
        } else {
            Phase::Working("Finding Figma imports…".into())
        },
        receiver: None,
    };
    // The dialog owns the only strong reference until discovery finishes.
    let lifetime = Arc::downgrade(&dialog.batches);
    dialog.start(tx, move |db, id, rev, _| {
        let batches = db.figma_imports(&id, rev)?;
        if let Some(revisions) = revisions {
            let (head, doc) = db.current_design(&id)?;
            if head.revision != rev {
                return Ok(Event::Failed("Design changed".into()));
            }
            let offers = sheet_db::figma::discover_while(&doc, &batches, &revisions, || {
                lifetime.strong_count() > 0
            });
            Ok(Event::Discovered(batches, offers))
        } else {
            Ok(Event::Loaded(batches))
        }
    });
    app.figma_import.review = Some(dialog);
}

pub fn discover(app: &mut App, revisions: Vec<i64>, tx: &mut Tx) {
    if revisions.is_empty() {
        return;
    }
    open_dialog(app, tx, Some(revisions));
}

impl Dialog {
    pub fn visible(&self) -> bool {
        !matches!(self.phase, Phase::Discovering)
    }

    pub fn saving(&self) -> bool {
        matches!(self.phase, Phase::Saving(..))
    }

    fn start(
        &mut self,
        tx: &mut Tx,
        work: impl FnOnce(Db, String, i64, mpsc::Sender<Event>) -> Result<Event, sheet_db::DbError>
        + Send
        + 'static,
    ) {
        let (send, recv) = mpsc::channel();
        let (path, id, rev) = (self.path.clone(), self.design.clone(), self.revision);
        let result = std::thread::Builder::new()
            .name("sheet-relink".into())
            .spawn(move || {
                sheet_render::workers::background_thread();
                let result = Db::open_worker(&path).and_then(|db| work(db, id, rev, send.clone()));
                let _ = send.send(result.unwrap_or_else(|err| Event::Failed(err.to_string())));
            });
        match result {
            Ok(_) => {
                self.receiver = Some(recv);
                tx.wake_after(Duration::from_millis(50));
            }
            Err(err) => self.phase = Phase::Message(err.to_string()),
        }
    }
    fn choose(&mut self, index: usize, tx: &mut Tx) {
        let Some(lib) = self.library else {
            self.library = Some(index);
            return;
        };
        if lib == index {
            return;
        }
        self.kit = Some(index);
        let batches = self.batches.clone();
        self.phase = Phase::Working("Reading component bindings…".into());
        self.start(tx, move |db, id, rev, send| {
            let (head, doc) = db.current_design(&id)?;
            if head.revision != rev {
                return Ok(Event::Failed(
                    "The design changed. Reopen the review.".into(),
                ));
            }
            Ok(Event::Reviewed(batches[index].review_while(
                &doc,
                &batches[lib],
                |i, n| send.send(Event::Progress(i, n)).is_ok(),
            )))
        });
    }
    fn save(&mut self, tx: &mut Tx) {
        let Phase::Ready(review) = &mut self.phase else {
            return;
        };
        if review.conflict(&self.excluded).is_some() {
            return;
        }
        let operations: Vec<_> = std::mem::take(&mut review.groups)
            .into_iter()
            .filter(|(name, _)| !self.excluded.contains(name))
            .flat_map(|(_, ops)| ops)
            .collect();
        if operations.is_empty() {
            return;
        }
        self.phase = Phase::Saving(0, operations.len());
        self.start(tx, move |db, id, rev, send| {
            db.apply_import_with_progress(
                &id,
                None,
                rev,
                &Transaction::new("Relink components", operations),
                &[],
                &mut |i, n| {
                    let _ = send.send(Event::Progress(i, n));
                },
            )
            .map(Event::Saved)
        });
    }
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    if app.figma_import.review.as_ref().is_some_and(|d| {
        !d.saving()
            && !app.editor().is_some_and(|ed| {
                ed.design.id == d.design && ed.branch.is_none() && ed.revision() == d.revision
            })
    }) {
        app.figma_import.review = None;
        return true;
    }
    let Some(d) = app.figma_import.review.as_mut() else {
        return false;
    };
    let Some(rx) = &d.receiver else { return false };
    let mut changed = false;
    let event = loop {
        match rx.try_recv() {
            Ok(Event::Progress(i, n)) => {
                d.phase = if d.saving() {
                    Phase::Saving(i, n)
                } else {
                    Phase::Working(format!("Checked {i} of {n} references"))
                };
                changed = true;
            }
            Ok(event) => break event,
            Err(TryRecvError::Empty) => {
                tx.wake_after(Duration::from_millis(60));
                return changed;
            }
            Err(TryRecvError::Disconnected) => {
                break Event::Failed(
                    "The worker stopped. Reopen the design to check its current links.".into(),
                );
            }
        }
    };
    d.receiver = None;
    if d.automatic && matches!(&event, Event::Discovered(_, offers) if offers.is_empty())
        || d.automatic
            && matches!(d.phase, Phase::Discovering)
            && matches!(&event, Event::Failed(_))
    {
        app.figma_import.review = None;
        return true;
    }
    d.phase = match event {
        Event::Discovered(batches, offers) => {
            d.batches = Arc::new(batches);
            Phase::Offers(offers)
        }
        Event::Loaded(batches) if batches.len() < 2 => Phase::Message(
            "Import a library and a second Figma file into this design first.".into(),
        ),
        Event::Loaded(batches) => {
            d.batches = Arc::new(batches);
            Phase::Choose
        }
        Event::Reviewed(report) => Phase::Ready(report),
        Event::Saved(Applied::Applied {
            revision,
            document,
            inverse,
            ..
        }) => {
            let count = if let Phase::Saving(_, n) = d.phase {
                n
            } else {
                0
            };
            let owner = match &mut app.screen {
                crate::Screen::Editor(ed) if ed.design.id == d.design => Some(ed.as_mut()),
                _ => app
                    .background
                    .iter_mut()
                    .find(|ed| ed.design.id == d.design)
                    .map(Box::as_mut),
            };
            if let (Ok(db), Some(ed)) = (&app.db, owner)
                && ed.branch.is_none()
                && ed.revision() <= revision
            {
                ed.accept_commit(db, revision, document);
                ed.record_undo(inverse);
                d.revision = revision;
            }
            Phase::Message(format!(
                "Linked {count} references. All original definitions are still available."
            ))
        }
        Event::Saved(_) => {
            Phase::Message("The design changed. Reopen the review before applying links.".into())
        }
        Event::Failed(reason) => Phase::Message(reason),
        Event::Progress(..) => return changed,
    };
    true
}

fn current(app: &App) -> bool {
    !app.figma_import.is_importing() && app.figma_import.review.as_ref().is_some_and(|d| {
        app.editor().is_some_and(|ed| {
            ed.design.id == d.design
                && ed.branch.is_none()
                && ed.revision() == d.revision
                && ed.gesture.is_idle()
        })
    })
}

fn close(app: &mut App) {
    if !app
        .figma_import
        .review
        .as_ref()
        .is_some_and(|d| matches!(d.phase, Phase::Saving(..)))
    {
        app.figma_import.review = None;
    }
}

pub fn view(t: &Theme, d: &Dialog) -> El {
    let mut content = col().w(510.).padding(20.).gap(14.).child(label(
        "Review component links",
        ty::HEADING,
        t.ink,
    ));
    let mut actions = row().w_full().gap(8.).justify_end();
    if !matches!(d.phase, Phase::Saving(..)) {
        actions = actions.child(
            secondary(
                t,
                "relink/close",
                if d.automatic { "Not now" } else { "Close" },
            )
            .on_press(close),
        );
    }
    let mut list = col().w_full().gap(6.);
    match &d.phase {
        Phase::Discovering => {}
        Phase::Offers(offers) => {
            content = content.child(label(if offers.len() == 1 { "Recommended component links".to_string() } else { "Multiple directions found. Choose one to review; directions are applied separately.".to_string() }, ty::SM, t.ink).wrap().w_full());
            for (i, (lib, kit, report)) in offers.iter().enumerate() {
                let count: usize = report.groups.values().map(Vec::len).sum();
                list = list.child(
                    secondary(
                        t,
                        &format!("relink/offer/{i}"),
                        format!(
                            "Review {count} links: {} using {}",
                            d.batches[*kit].title(),
                            d.batches[*lib].title()
                        ),
                    )
                    .w_full()
                    .on_press(move |app: &mut App| {
                        if let Some(d) = &mut app.figma_import.review
                            && let Phase::Offers(offers) = &mut d.phase
                        {
                            let (lib, kit, report) = offers.remove(i);
                            d.library = Some(lib);
                            d.kit = Some(kit);
                            d.phase = Phase::Ready(report);
                        }
                    }),
                );
            }
            if offers.len() == 1 && offers[0].2.conflicts.is_empty() {
                actions =
                    actions.child(primary(t, "relink/link-all", "Link all verified").on_press(
                        |app: &mut App, tx: &mut Tx| {
                            if !current(app) {
                                return;
                            }
                            if let Some(d) = &mut app.figma_import.review
                                && let Phase::Offers(offers) = &mut d.phase
                            {
                                let (lib, kit, report) = offers.remove(0);
                                d.library = Some(lib);
                                d.kit = Some(kit);
                                d.phase = Phase::Ready(report);
                                d.save(tx);
                            }
                        },
                    ));
            }
        }
        Phase::Working(text) | Phase::Message(text) => {
            list = list.child(label(text.clone(), ty::SM, t.ink).wrap().w_full())
        }
        Phase::Saving(done, count) => {
            list = list.child(label(
                if done == count {
                    "Saving links…".to_string()
                } else {
                    format!("Applying {done} of {count} links…")
                },
                ty::SM,
                t.ink,
            ))
        }
        Phase::Choose => {
            let prompt = if let Some(lib) = d.library {
                format!(
                    "Use {} as the library. Choose the import to update.",
                    d.batches[lib].title()
                )
            } else {
                "Choose the library whose definitions you want to use.".into()
            };
            content = content.child(label(prompt, ty::SM, t.ink).wrap().w_full());
            for (i, batch) in d.batches.iter().enumerate() {
                if Some(i) == d.library || (d.library.is_none() && batch.definitions.is_empty()) {
                    continue;
                }
                list = list.child(
                    secondary(t, &format!("relink/import/{i}"), batch.title())
                        .w_full()
                        .on_press(move |app: &mut App, tx: &mut Tx| {
                            if let Some(d) = &mut app.figma_import.review {
                                d.choose(i, tx);
                            }
                        }),
                );
            }
        }
        Phase::Ready(report) => {
            let selected: usize = report
                .groups
                .iter()
                .filter(|(name, _)| !d.excluded.contains(*name))
                .map(|(_, v)| v.len())
                .sum();
            if let (Some(lib), Some(kit)) = (d.library, d.kit) {
                content = content.child(
                    label(
                        format!(
                            "Update {} using {}",
                            d.batches[kit].title(),
                            d.batches[lib].title()
                        ),
                        ty::SM,
                        t.ink,
                    )
                    .wrap()
                    .w_full(),
                );
            }
            content = content.child(label(
                format!(
                    "{selected} selected of {} references · {} skipped",
                    report.total,
                    report.skipped.values().sum::<usize>()
                ),
                ty::SM,
                t.ink,
            ));
            for (i, (name, ops)) in report.groups.iter().enumerate() {
                let mark = if d.excluded.contains(name) {
                    "○"
                } else {
                    "✓"
                };
                let name = name.clone();
                list = list.child(
                    secondary(
                        t,
                        &format!("relink/group/{i}"),
                        format!("{mark}   {name}   ·   {}", ops.len()),
                    )
                    .w_full()
                    .on_press(move |app: &mut App| {
                        if let Some(d) = &mut app.figma_import.review
                            && !d.excluded.remove(&name)
                        {
                            d.excluded.insert(name.clone());
                        }
                    }),
                );
            }
            for (reason, n) in &report.skipped {
                list = list.child(
                    label(format!("{n}   {reason}"), ty::XS, t.muted_fg)
                        .wrap()
                        .w_full(),
                );
            }
            if let Some((a, b)) = report.conflict(&d.excluded) {
                let message = if a == b {
                    format!("Exclude {a} because its links overlap.")
                } else {
                    format!("Choose either {a} or {b}. Both change the same layers.")
                };
                content = content.child(label(message, ty::SM, t.ink).wrap().w_full());
            } else if selected > 0 {
                actions = actions.child(
                    primary(t, "relink/apply", format!("Link {selected}")).on_press(
                        |app: &mut App, tx: &mut Tx| {
                            if !current(app) {
                                return;
                            }
                            if let Some(d) = &mut app.figma_import.review {
                                d.save(tx);
                            }
                        },
                    ),
                );
            }
        }
    }
    if d.library.is_some() && matches!(d.phase, Phase::Choose | Phase::Ready(_)) {
        actions = actions.child(secondary(t, "relink/back", "Start over").on_press(
            |app: &mut App| {
                if let Some(d) = &mut app.figma_import.review {
                    d.library = None;
                    d.kit = None;
                    d.excluded.clear();
                    d.phase = Phase::Choose;
                }
            },
        ));
    }
    content = content
        .child(
            col()
                .key("relink/list")
                .w_full()
                .max_h(320.)
                .shrink()
                .scroll(ScrollSpec::default())
                .child(list),
        )
        .child(actions);
    modal(t, "relink/dialog", content, |_| {})
        .role("dialog")
        .label("Review component links")
        .modal(false, close)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_review_shows_save_errors_and_delivers_undo_to_the_parked_editor() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::init_at(dir.path().join("sheet.db"), true);
        app.create();
        let id = app.editor().unwrap().design.id.clone();
        let mut rt = rune::Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
        rt.update(|app, tx| {
            discover(app, vec![1], tx);
            let dialog = app.figma_import.review.as_mut().unwrap();
            assert!(!dialog.visible());
            let (send, recv) = mpsc::channel();
            dialog.receiver = Some(recv);
            dialog.phase = Phase::Saving(0, 1);
            app.open_figma_files(vec!["blocked.fig".into()]);
            assert!(crate::figma_import::progress_dialog(&Theme::light(), &app.figma_import).is_none());
            assert!(app.editor().unwrap().status.as_deref().unwrap().contains("finish saving"));
            send.send(Event::Failed("Save failed".into())).unwrap();
            assert!(poll(app, tx));
            let mut dialog = app.figma_import.review.take().unwrap();
            assert!(matches!(&dialog.phase, Phase::Message(reason) if reason == "Save failed"));
            app.create();
            let db = app.db.as_ref().unwrap();
            let edit = Transaction::new(
                "Test",
                vec![sheet_model::Operation::PageSetName {
                    name: Some("Linked".into()),
                }],
            );
            let saved = db.apply(&id, dialog.revision, &edit, "editor").unwrap();
            let (send, recv) = mpsc::channel();
            dialog.receiver = Some(recv);
            dialog.phase = Phase::Saving(0, 1);
            send.send(Event::Saved(saved)).unwrap();
            app.figma_import.review = Some(dialog);
            assert!(poll(app, tx));
            let ed = app
                .background
                .iter_mut()
                .find(|ed| ed.design.id == id)
                .unwrap();
            assert_eq!(ed.doc.metadata.page_one_name.as_deref(), Some("Linked"));
            ed.undo(app.db.as_ref().unwrap());
            assert_eq!(ed.doc.metadata.page_one_name, None);
        });
    }
}
