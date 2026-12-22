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
    Working(String),
    Choose,
    Ready(Review),
    Saving(usize, usize),
    Message(String),
}
enum Event {
    Loaded(Vec<ImportBatch>),
    Progress(usize, usize),
    Reviewed(Review),
    Saved(Applied),
    Failed(String),
}

pub fn open(app: &mut App, tx: &mut Tx) {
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
        design: editor.design.id.clone(),
        revision: editor.revision(),
        path,
        batches: Default::default(),
        library: None,
        kit: None,
        excluded: Default::default(),
        phase: Phase::Working("Finding Figma imports…".into()),
        receiver: None,
    };
    dialog.start(tx, |db, id, rev, _| {
        db.figma_imports(&id, rev).map(Event::Loaded)
    });
    app.figma_import.review = Some(dialog);
}

impl Dialog {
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
            Ok(Event::Reviewed(batches[index].review(
                &doc,
                &batches[lib],
                |i, n| {
                    let _ = send.send(Event::Progress(i, n));
                },
            )))
        });
    }
    fn save(&mut self, tx: &mut Tx) {
        let Phase::Ready(review) = &mut self.phase else {
            return;
        };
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
    d.phase = match event {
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
            if let (Ok(db), crate::Screen::Editor(ed)) = (&app.db, &mut app.screen)
                && ed.design.id == d.design
                && ed.branch.is_none()
                && ed.revision() <= revision
            {
                ed.accept_commit(db, revision, document);
                ed.record_undo(inverse);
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
        actions = actions.child(secondary(t, "relink/close", "Close").on_press(close));
    }
    let mut list = col().w_full().gap(6.);
    match &d.phase {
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
            if selected > 0 {
                actions = actions.child(
                    primary(t, "relink/apply", format!("Link {selected}")).on_press(
                        |app: &mut App, tx: &mut Tx| {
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
