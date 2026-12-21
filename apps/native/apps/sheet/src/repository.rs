//! History owns the connection, one per Main or draft. Keep Git, file IO,
//! database reads of historical canvases and GPU comparisons off the UI thread.
pub mod approval;
pub mod picker;

use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use rune::{El, Pixels, Tx, col, el, row};
use sheet_db::{
    Db, VersionSummary,
    branches::Draft,
    repository::{Link, Opened, Status},
};
use sheet_model::Document;
use sheet_render::capture::{decode_png, review};

use crate::{
    App, Screen,
    editor::{Editor, RightTab},
    icons::{icon, solid},
    menu::{Item, Menu},
    theme::{Theme, ty},
    widgets::{ghost, icon_button, label, modal},
};

#[derive(Clone, PartialEq)]
struct Target {
    design: String,
    draft: Option<String>,
}

impl Target {
    fn of(ed: &Editor) -> Self {
        Self { design: ed.design.id.clone(), draft: ed.branch.as_ref().map(|b| b.id.clone()) }
    }
}

enum Done {
    Open(Opened),
    Linked(String),
    Compare(VisualReview),
}

pub struct Job {
    target: Option<Target>,
    pub progress: &'static str,
    done: mpsc::Receiver<Result<Done, String>>,
}

type Inspection = Result<(Status, Vec<String>), String>;

#[derive(Default)]
pub enum Checkout {
    #[default]
    Unknown,
    Checking(mpsc::Receiver<Inspection>),
    Ready(Inspection),
}

fn inspect(app: &mut App, tx: &mut Tx) -> bool {
    let wake = app.save_wake.clone();
    let Some(ed) = app.editor_mut().filter(|e| e.right_open && e.right == RightTab::History) else { return false };
    let Some(link) = ed.repository.as_ref() else { return false };
    match &ed.checkout {
        Checkout::Unknown => {
            let (send, done) = mpsc::channel();
            let (link, id) = (link.clone(), ed.design.id.clone());
            ed.checkout = match sheet_render::workers::spawn_background(move || {
                let _ = send.send(link.inspect(&id).map_err(|e| e.to_string()));
                if let Some(wake) = wake {
                    wake();
                }
            }) {
                Ok(()) => Checkout::Checking(done),
                Err(e) => Checkout::Ready(Err(e.to_string())),
            };
            tx.wake_after(std::time::Duration::from_millis(100));
        }
        Checkout::Checking(receiver) => match receiver.try_recv() {
            Ok(result) => ed.checkout = Checkout::Ready(result),
            Err(mpsc::TryRecvError::Disconnected) => ed.checkout = Checkout::Ready(Err("Refresh to check Git again.".into())),
            Err(mpsc::TryRecvError::Empty) => {
                tx.wake_after(std::time::Duration::from_millis(100));
                return false;
            }
        },
        Checkout::Ready(_) => return false,
    }
    if let Checkout::Ready(Err(message)) = &ed.checkout {
        ed.status = Some(format!("Git error. {message}"));
        ed.status_seen = None;
    }
    true
}

pub fn agent_notice(ed: &mut Editor, db: &Db, since: &mut i64) -> Result<bool, sheet_db::DbError> {
    let Some((stamp, error)) = db.git_notice(&ed.design.id, ed.branch.as_ref().map(|b| b.id.as_str()), *since)? else { return Ok(false) };
    *since = stamp;
    ed.checkout = Checkout::Unknown;
    if ed.right_open && ed.right == RightTab::History {
        ed.refresh_versions(db);
    }
    if let Some(message) = error {
        ed.status = Some(format!("Git error. {message}"));
        ed.status_seen = None;
    }
    Ok(true)
}

fn status(app: &mut App, message: String) {
    match &mut app.screen {
        Screen::Editor(e) => {
            e.status = Some(message);
            e.status_seen = None;
        }
        Screen::Home(_) => app.git_home_error = Some((message, 0.)),
    }
}

fn run(app: &mut App, message: &'static str, work: impl FnOnce(&Db) -> Result<Done, String> + Send + 'static) {
    if app.git_job.is_some() {
        status(app, "Wait for the current History action to finish.".into());
        return;
    }
    let Some(path) = app.db.as_ref().ok().and_then(Db::database_path).map(PathBuf::from) else {
        status(app, "Open a saved library to work with Git.".into());
        return;
    };
    let (send, done) = mpsc::channel();
    let wake = app.save_wake.clone();
    // A slow clone must leave the shared thumbnail and rendering workers free.
    match std::thread::Builder::new().name("sheet-history".into()).stack_size(8 * 1024 * 1024).spawn(move || {
        sheet_render::workers::background_thread();
        let result = Db::open_worker(&path).map_err(|e| e.to_string()).and_then(|db| work(&db));
        let _ = send.send(result);
        if let Some(wake) = wake {
            wake();
        }
    }) {
        Ok(_) => {
            app.git_job = Some(Job { target: app.editor().map(Target::of), progress: message, done });
            if app.editor().is_some() {
                status(app, message.into());
            }
        }
        Err(e) => status(app, format!("Could not start the History action ({e}). Try again.")),
    }
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let Some(job) = &app.git_job else { return inspect(app, tx) };
    if app.editor().is_some_and(|e| !e.gesture.is_idle()) {
        tx.wake_after(std::time::Duration::from_millis(80));
        return false;
    }
    let result = match job.done.try_recv() {
        Ok(done) => done,
        Err(mpsc::TryRecvError::Empty) => {
            if app.save_wake.is_none() {
                tx.wake_after(std::time::Duration::from_millis(80));
            }
            return false;
        }
        Err(_) => Err("History stopped unexpectedly. Reopen History and try again.".into()),
    };
    let target = job.target.clone();
    let current = target == app.editor().map(Target::of);
    app.git_job = None;
    if !current {
        // A connection may finish while its tab is parked. Keep its History
        // and progress notice in sync without switching the active design.
        if let Some(target) = target
            && let Some(ed) = app.background.iter_mut().find(|ed| Target::of(ed) == target)
            && let Ok(db) = &app.db
        {
            ed.checkout = Checkout::Unknown;
            ed.status_seen = None;
            ed.status = match result {
                Ok(Done::Linked(message)) => Some(message),
                Err(message) => Some(format!("Git error. {message}")),
                _ => None,
            };
            ed.refresh_versions(db);
            return true;
        }
        if let Err(error) = result {
            status(app, format!("Git error. {error}"));
        }
        return true;
    }
    match result {
        Ok(Done::Open(opened)) => {
            app.open(&opened.design);
            app.with_editor(|ed, db| {
                if ed.design.id != opened.design {
                    return;
                }
                if ed.branch.as_ref().map(|d| &d.id) != opened.draft.as_ref() {
                    ed.switch_branch(db, opened.draft.as_deref());
                    if ed.branch.as_ref().map(|d| &d.id) != opened.draft.as_ref() {
                        return;
                    }
                }
                ed.set_right(db, RightTab::History);
                ed.status = Some(if opened.draft.is_some() { "Opened the Git draft. Main is unchanged." } else { "Opened from Git." }.into());
            });
            crate::tabs::reveal_active(app, tx);
        }
        Ok(Done::Linked(message)) => app.with_editor(|ed, db| {
            ed.checkout = Checkout::Unknown;
            ed.status = Some(message);
            ed.status_seen = None;
            ed.refresh_versions(db);
        }),
        Ok(Done::Compare(view)) => {
            if let Some(ed) = app.editor_mut() {
                ed.status = None;
                ed.visual_review = Some(view);
            }
        }
        Err(message) => {
            if let Some(ed) = app.editor_mut() {
                ed.checkout = Checkout::Unknown;
            }
            status(app, format!("Git error. {message}"));
        }
    }
    inspect(app, tx);
    true
}

pub fn open(_: &mut App, tx: &mut Tx) {
    tx.open_folder(rune::FileDialogOptions { title: "Open a Git repository or design folder".into(), ..Default::default() }, |app: &mut App, result, _| {
        match result {
            Ok(Some(dir)) => read(app, dir),
            Ok(None) => {}
            Err(e) => status(app, format!("Could not open the folder picker ({e}).")),
        }
    });
}

fn read(app: &mut App, dir: PathBuf) {
    run(app, "Opening from Git…", move |db| db.open_repository(&dir).map(Done::Open).map_err(|e| e.to_string()));
}

fn connect_folder(app: &mut App, tx: &mut Tx) {
    let Some(target) = app.editor().map(Target::of) else { return };
    tx.open_folder(rune::FileDialogOptions { title: "Connect a Git repository or worktree".into(), ..Default::default() }, move |app: &mut App, result, _| {
        if app.editor().map(Target::of).as_ref() != Some(&target) {
            return;
        }
        match result {
            Ok(Some(dir)) => {
                let target = target.clone();
                run(app, "Connecting…", move |db| {
                    let link = db.connect_repository(&target.design, target.draft.as_deref(), &dir).map_err(|e| e.to_string())?;
                    Ok(Done::Linked(format!("Connected to {}. Saved versions stay local until you write them.", link.tree.branch)))
                });
            }
            Ok(None) => {}
            Err(e) => status(app, format!("Could not open the folder picker ({e}).")),
        }
    });
}

fn publish(app: &mut App, link: Link, version: String) {
    let Some(target) = app.editor().map(Target::of) else { return };
    run(app, "Writing checkpoint…", move |db| {
        db.publish_version(&target.design, target.draft.as_deref(), &version, &link).map_err(|e| e.to_string())?;
        Ok(Done::Linked(format!("Written to {}. Commit the design folder with your code.", link.tree.branch)))
    });
}

fn menu(app: &mut App) {
    if app.git_job.is_some() {
        status(app, "Wait for the current History action to finish.".into());
        return;
    }
    let Some(ed) = app.editor() else { return };
    let Some(link) = ed.repository.as_ref() else { return };
    let dir = link.tree.root.join("design").join(&ed.design.id);
    let mut menu = Menu::new("git/options", move |app, action, tx| match action {
        "refresh" => app.with_editor(|e, db| e.set_right(db, RightTab::History)),
        "commit" => {
            let Some(ed) = app.editor() else { return };
            let Some(link) = ed.repository.clone() else { return };
            let target = Target::of(ed);
            run(app, "Committing design…", move |db| {
                let hash = db.commit_repository(&target.design, target.draft.as_deref(), &link).map_err(|e| e.to_string())?;
                Ok(Done::Linked(format!("Committed {hash:.8} on {}. Push from your Git client.", link.tree.branch)))
            });
        }
        "read" => read(app, dir.clone()),
        "link" => picker::open(app, tx),
        "copy" => {
            let Some(link) = app.editor().and_then(|e| e.repository.as_ref()) else { return };
            tx.copy_then(link.tree.root.display().to_string(), |app: &mut App, result, _| {
                status(app, if result.is_ok() { "Copied checkout path." } else { "Could not copy the checkout path. Check clipboard access." }.into());
            });
        }
        "disconnect" => app.with_editor(|ed, db| {
            ed.status = Some(match db.disconnect_repository(&ed.design.id, ed.branch.as_ref().map(|b| b.id.as_str())) {
                Ok(()) => {
                    ed.repository = None;
                    ed.checkout = Checkout::Unknown;
                    "Disconnected. The files in Git are unchanged.".into()
                }
                Err(e) => e.to_string(),
            });
        }),
        _ => {}
    });
    if matches!(ed.checkout, Checkout::Ready(Ok((Status::Written, _)))) && ed.versions.first().is_some_and(|v| Some(&v.id) == link.version.as_ref()) {
        menu = menu.item(Item::new("commit", "Commit only this design").icon(&solid::GIT_BRANCH)).separator();
    }
    if link.version.is_some() {
        menu = menu.item(Item::new("read", "Open changes from Git").icon(&solid::FILE_IMPORT));
    }
    app.open_menu(
        menu.item(Item::new("refresh", "Refresh Git status").icon(&solid::HISTORY))
            .item(Item::new("copy", "Copy checkout path").icon(&solid::COPY))
            .item(Item::new("link", "Change repository…").icon(&solid::FOLDER_OPEN))
            .separator()
            .item(Item::new("disconnect", "Disconnect").icon(&solid::LINK)),
    );
}

pub fn connection(t: &Theme, ed: &Editor) -> El {
    let line = row().w_full().items_center().gap(6.).child(icon("folder-branch", 15., t.muted_fg));
    let Some(link) = &ed.repository else {
        return line
            .child(label("Git repository", ty::MEDIUM, t.ink).grow(1.))
            .child(ghost(t, "git/connect", "Connect…").help("Choose a GitHub repository, paste a URL or open a local checkout").on_press(picker::open));
    };
    let name = link.tree.root.file_name().unwrap_or_default().to_string_lossy();
    let title = format!("{name} / {}", link.tree.branch);
    let mut location = link.tree.root.display().to_string();
    if let Checkout::Ready(Ok((_, remote))) = &ed.checkout
        && !remote.is_empty()
    {
        location.push_str(&format!(" · {}", remote.join(", ")));
    }
    let mut group = col().w_full().gap(4.).child(
        line.child(label(title, ty::MEDIUM, t.ink).truncate().min_w(0.).grow(1.).help(location))
            .child(icon_button(t, "git/options", "more", "Repository options").label("Repository options").on_press(menu)),
    );
    let note = match &ed.checkout {
        Checkout::Ready(Ok((Status::Switched(branch), _))) => {
            let folder = link.tree.root.clone();
            return group.child(label(format!("Checked out · {branch}"), ty::XS, t.muted_fg).truncate().w_full()).child(
                ghost(t, "git/branch", "Open current branch").on_press(move |a: &mut App| {
                    let Some(target) = a.editor().map(Target::of) else { return };
                    let folder = folder.clone();
                    run(a, "Opening branch…", move |db| {
                        db.repository_draft(&target.design, target.draft.as_deref(), &folder).map(Done::Open).map_err(|e| e.to_string())
                    });
                }),
            );
        }
        Checkout::Ready(Ok((Status::Incoming, _))) => {
            let folder = link.tree.root.join("design").join(&ed.design.id);
            return group.child(ghost(t, "git/incoming", "Review changes from Git").on_press(move |a: &mut App| read(a, folder.clone())));
        }
        Checkout::Ready(Ok((Status::Missing, _))) => {
            return group.child(label("Design folder missing. Restore it in Git or reconnect to write a new copy.", ty::XS, t.muted_fg).wrap().w_full());
        }
        Checkout::Ready(Ok((Status::ReviewIndex, _))) => {
            return group.child(label("Review staged, ignored or conflicted files in Git.", ty::XS, t.muted_fg).wrap().w_full());
        }
        Checkout::Ready(Ok((Status::Written, _))) => "Ready to commit",
        Checkout::Ready(Ok((Status::Committed, _))) => "Committed to Git",
        Checkout::Ready(Ok((Status::Local, _))) => "Save a version to write it to Git.",
        Checkout::Ready(Err(error)) => return group.child(label(error.clone(), ty::XS, t.muted_fg).wrap().w_full()),
        _ => return group.child(label("Checking Git…", ty::XS, t.muted_fg)),
    };
    if let Some(v) = ed.versions.first() {
        let version = v.id.clone();
        let connected = link.clone();
        group = group.child(if link.version.as_ref() == Some(&v.id) {
            label(note, ty::XS, t.muted_fg).wrap().w_full()
        } else {
            ghost(t, "git/write", "Write version to Git folder")
                .help(format!("Write “{}” to design/{} without staging or committing.", v.message, ed.design.id))
                .on_press(move |a: &mut App| publish(a, connected.clone(), version.clone()))
        });
    } else {
        group = group.child(label(note, ty::XS, t.muted_fg));
    }
    group
}

pub fn compare_draft(t: &Theme, draft: &Draft) -> El {
    let id = draft.id.clone();
    let revision = draft.revision;
    let name = draft.name.clone();
    icon_button(t, &format!("draft/compare/{id}"), "split-diff", "Compare draft with its starting point").label("Compare draft").on_press(move |a: &mut App| {
        let Some(e) = a.editor() else { return };
        let design = e.design.id.clone();
        let (id, name) = (id.clone(), name.clone());
        run(a, "Comparing draft…", move |db| {
            let (draft, base, doc) = db.draft(&design, &id).map_err(|e| e.to_string())?;
            if revision != draft.revision {
                return Err("The draft changed. Reopen History and compare again.".into());
            }
            compare(db, ["Starting point".into(), name], Arc::new(base), Arc::new(doc))
        });
    })
}

pub fn compare_version(t: &Theme, ed: &Editor, index: usize) -> El {
    let selected = ed.versions[index].clone();
    let previous = ed.versions.get(index + 1).cloned();
    let tip = if previous.is_some() { "Compare with previous version" } else { "Compare with current canvas" };
    icon_button(t, &format!("version/compare/{}", selected.id), "split-diff", tip)
        .label(tip)
        .on_press(move |a: &mut App| show_version(a, previous.clone(), selected.clone()))
}

fn show_version(app: &mut App, previous: Option<VersionSummary>, selected: VersionSummary) {
    let Some(current) = app.editor().map(|e| e.doc.clone()) else { return };
    run(app, "Comparing versions…", move |db| {
        let read = |v: &VersionSummary| db.version_document(&v.id).map(Arc::new).map_err(|e| e.to_string());
        let doc = read(&selected)?;
        match previous {
            Some(v) => compare(db, [v.message.clone(), selected.message], read(&v)?, doc),
            None => compare(db, [selected.message, "Current canvas".into()], doc, current),
        }
    });
}

fn compare(db: &Db, names: [String; 2], a: Arc<Document>, b: Arc<Document>) -> Result<Done, String> {
    let path = db.database_path().ok_or("The design library closed.")?.to_owned();
    let images = sheet_render::Images::embedded(Arc::new(move |id| Db::read_asset_at(&path, id).ok().flatten().map(|(_, bytes)| bytes)));
    let diff = a.diff(&b);
    let records = diff.added + diff.removed + diff.changed;
    let result = review::compare(a, &images, b, &images).map_err(|e| e.to_string())?;
    let frames = result.changes.len();
    let summary = format!("{records} {} · {frames} {}", if records == 1 { "change" } else { "changes" }, if frames == 1 { "frame" } else { "frames" });
    let mut view = VisualReview { names, summary, result, at: 0, pictures: [None, None] };
    view.show(0)?;
    Ok(Done::Compare(view))
}

pub struct VisualReview {
    names: [String; 2],
    summary: String,
    result: review::Comparison,
    at: usize,
    pictures: [Option<Pixels>; 2],
}

impl VisualReview {
    fn show(&mut self, index: usize) -> Result<(), String> {
        let Some(change) = self.result.changes.get(index) else { return Ok(()) };
        let image = |frame: &Option<review::Frame>| frame.as_ref().map(|f| decode_png(&f.png)).transpose().map_err(|e| e.to_string());
        self.pictures = [image(&change.before)?, image(&change.after)?];
        self.at = index;
        Ok(())
    }
}

pub fn dismiss(app: &mut App) {
    if let Some(ed) = app.editor_mut() {
        ed.visual_review = None;
    }
}

pub fn step(app: &mut App, by: isize) {
    if let Some(v) = app.editor_mut().and_then(|e| e.visual_review.as_mut())
        && let Some(next) = v.at.checked_add_signed(by)
        && let Err(e) = v.show(next)
    {
        status(app, e);
    }
}

pub fn dialog(t: &Theme, view: &VisualReview, window: (f32, f32)) -> El {
    let total = view.result.changes.len();
    let mut panel = col()
        .key("visual/content")
        .role("dialog")
        .label("Compare designs")
        .modal(true, dismiss)
        .size((window.0 - 48.).clamp(300., 1060.), (window.1 - 64.).clamp(240., 740.))
        .padding(18.)
        .gap(14.);
    let mut heading = row()
        .w_full()
        .items_center()
        .gap(8.)
        .child(icon("split-diff", 17., t.muted_fg))
        .child(label("Compare", ty::TITLE, t.ink))
        .child(label(view.summary.clone(), ty::SM, t.muted_fg).truncate().min_w(0.).grow(1.));
    if total > 1 {
        let start = view.at == 0;
        let end = view.at + 1 == total;
        heading = heading
            .child(
                icon_button(t, "visual/prev", "chevron-left", "Previous frame")
                    .disabled(start)
                    .opacity(if start { 0.4 } else { 1. })
                    .on_press(|a: &mut App| step(a, -1)),
            )
            .child(label(format!("{} / {total}", view.at + 1), ty::MONO_XS, t.muted_fg))
            .child(
                icon_button(t, "visual/next", "chevron-right", "Next frame")
                    .disabled(end)
                    .opacity(if end { 0.4 } else { 1. })
                    .on_press(|a: &mut App| step(a, 1)),
            );
    }
    panel = panel.child(heading.child(icon_button(t, "visual/close", "close", "Close comparison").on_press(dismiss)));
    if let Some(change) = view.result.changes.get(view.at) {
        let mut pair = row().w_full().min_h(0.).grow(1.).gap(12.);
        for (i, side) in ["Before", "After"].into_iter().enumerate() {
            let canvas = el().w_full().min_h(0.).grow(1.).radius(9.).fill(t.well).center();
            let canvas = match &view.pictures[i] {
                Some(pixels) => canvas.pixels_fit(pixels, rune::SurfaceFit::Fit),
                None => canvas.child(label("Absent", ty::SM, t.muted_fg)),
            };
            pair = pair.child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .h_full()
                    .gap(8.)
                    .child(
                        row()
                            .w_full()
                            .gap(6.)
                            .items_center()
                            .child(label(side, ty::SM, t.muted_fg))
                            .child(label(view.names[i].clone(), ty::MEDIUM, t.ink).truncate().min_w(0.).grow(1.)),
                    )
                    .child(canvas),
            );
        }
        panel = panel.child(pair).child(
            row()
                .w_full()
                .items_center()
                .gap(8.)
                .child(label(change.description(), ty::MEDIUM, t.ink).truncate().grow(1.).min_w(0.).help(change.description()))
                .child(label(change.kind(), ty::SM, t.muted_fg)),
        );
    } else {
        panel = panel.child(
            col()
                .grow(1.)
                .w_full()
                .center()
                .gap(6.)
                .child(label("No visible frame changes", ty::MEDIUM, t.ink))
                .child(label(format!("{}  →  {}", view.names[0], view.names[1]), ty::SM, t.muted_fg).truncate().max_w(window.0 * 0.6)),
        );
    }
    if view.result.incomplete {
        panel = panel.child(label("Some images were unavailable offline. Check the original design.", ty::SM, t.muted_fg).wrap().w_full());
    }
    modal(t, "visual", panel, dismiss)
}
