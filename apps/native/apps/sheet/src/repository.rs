//! Work with a project's files and Git off the UI thread: saving and opening
//! folders, and the commits History shows. Switching and creating branches is all Sheet changes in Git.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use rune::time::Instant;

use rune::{El, Pixels, TextEdit, Tx, col, el, row, text_input};
use sheet_db::Db;
use sheet_db::repository::Snapshot;
use sheet_db::repository::branch;
use sheet_db::repository::conflict::Conflict;
use sheet_db::repository::history::{self, Commit, History, Restored, Stamps, stamps};
use sheet_model::Document;
use sheet_render::capture::{decode_png, review};

use crate::{
    App, Screen,
    editor::{RESTORE_STALE, RightTab},
    icons::{icon, solid},
    menu::{Item, Menu},
    theme::{Theme, ty},
    widgets::{field_input, icon_button, label, modal, primary, secondary},
};

enum Done {
    Compare(VisualReview),
    Restored { subject: String, restored: Restored },
    Branches { root: PathBuf, names: Vec<String>, anchor: &'static str },
    Switched(String),
    Resolved,
    Project,
    Saved,
}

pub struct Job {
    design: Option<String>,
    pub progress: &'static str,
    done: mpsc::Receiver<Result<Done, String>>,
}

type Read = Result<Option<History>, String>;

/// The open design's Git log. `None` inside means the project is not in a repository.
#[derive(Default)]
pub struct Log {
    pub stale: bool,
    /// The checked-out branch, shown beside the design's name.
    pub branch: Option<String>,
    branch_checked: Option<Instant>,
    pub read: Option<Read>,
    reading: Option<mpsc::Receiver<(Read, Stamps)>>,
    stamps: Stamps,
    checked: Option<Instant>,
}

/// Follows a switch made outside Sheet. One small file read, at most once a second.
pub fn follow(root: Option<&Path>, branch: &mut Option<String>, checked: &mut Option<Instant>) -> bool {
    if checked.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
        return false;
    }
    *checked = Some(Instant::now());
    let now = root.and_then(branch::current);
    let changed = now != *branch;
    *branch = now;
    changed
}

pub fn follow_branch(ed: &mut crate::editor::Editor) -> bool {
    // The owner's desktop tells a page.
    if crate::LINKED { return false; }
    let changed = follow(ed.files.as_ref().map(|f| f.root.as_path()), &mut ed.git.branch, &mut ed.git.branch_checked);
    if changed {
        // Restoring was confirmed for the other branch's files, even if this one's are the same.
        ed.withdraw_stale_branch();
    }
    changed
}

/// Which designs of a project have uncommitted changes, for the dots beside their names.
#[derive(Default)]
pub struct Uncommitted {
    root: Option<PathBuf>,
    pub ids: BTreeSet<String>,
    pub stale: bool,
    reading: Option<mpsc::Receiver<BTreeSet<String>>>,
}

/// Asks Git about the project on screen. Without an answer there are no dots.
fn read_uncommitted(app: &mut App) {
    let (root, _) = crate::breadcrumb::checkout(app);
    let state = &mut app.uncommitted;
    state.stale = false;
    if state.root != root {
        state.ids.clear();
    }
    state.root.clone_from(&root);
    state.reading = None;
    let (Some(root), Some(path)) = (root, app.db.as_ref().ok().and_then(Db::database_path).map(PathBuf::from)) else { return };
    let (send, reading) = mpsc::channel();
    let wake = app.save_wake.clone();
    if sheet_render::workers::spawn_background(move || {
        let ids = Db::open_worker(&path).and_then(|db| db.uncommitted(&root)).unwrap_or_default();
        let _ = send.send(ids);
        if let Some(wake) = wake {
            wake();
        }
    }).is_ok() {
        state.reading = Some(reading);
    }
}

/// Keeps Home's dots current. It asks again when the library, the project or the window's focus changed.
pub fn poll_uncommitted(app: &mut App, tx: &mut Tx) -> bool {
    let Screen::Home(_) = &app.screen else {
        app.uncommitted.stale = true;
        return false;
    };
    if let Some(reading) = &app.uncommitted.reading {
        match reading.try_recv() {
            Ok(ids) => {
                app.uncommitted.reading = None;
                if app.uncommitted.ids != ids {
                    app.uncommitted.ids = ids;
                    app.with_home(|h, _| h.redraw_rows());
                    return true;
                }
            }
            Err(mpsc::TryRecvError::Empty) if app.save_wake.is_none() => tx.wake_after(Duration::from_millis(100)),
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => app.uncommitted.reading = None,
        }
        return false;
    }
    if app.uncommitted.stale || app.uncommitted.root != crate::breadcrumb::checkout(app).0 {
        read_uncommitted(app);
        // The reader wakes a window itself; headless runs have to look.
        if app.uncommitted.reading.is_some() && app.save_wake.is_none() {
            tx.wake_after(Duration::from_millis(100));
        }
    }
    false
}

/// The dots for a menu about to open: Git's answer if it comes at once, else the last one.
#[cfg(target_os = "macos")]
pub fn uncommitted_now(app: &mut App) {
    read_uncommitted(app);
    if let Some(ids) = app.uncommitted.reading.as_ref().and_then(|r| r.recv_timeout(MENU_WAIT).ok()) {
        app.uncommitted.ids = ids;
        app.uncommitted.reading = None;
    }
}

fn git_dir(read: Option<&Read>, root: &Path) -> PathBuf {
    match read {
        Some(Ok(Some(history))) => history.git_dir.clone(),
        _ => root.join(".git"),
    }
}

/// Keeps the log current while History is on screen, checking at most once a second.
fn poll_log(app: &mut App, tx: &mut Tx) -> bool {
    const EVERY: Duration = Duration::from_secs(1);
    if crate::LINKED { return false; }
    let wake = app.save_wake.clone();
    let Some(ed) = app.editor_mut().filter(|e| e.right_open && e.right == RightTab::History) else { return false };
    let Some((root, folder)) = ed.files.as_ref().filter(|f| !f.missing).and_then(|f| Some((f.root.clone(), f.folder.clone()?))) else {
        return ed.git.read.take().is_some();
    };
    let id = ed.design.id.clone();
    let log = &mut ed.git;
    if let Some(done) = &log.reading {
        let (read, stamps) = match done.try_recv() {
            Ok(done) => done,
            Err(mpsc::TryRecvError::Empty) => {
                tx.wake_after(Duration::from_millis(100));
                return false;
            }
            Err(mpsc::TryRecvError::Disconnected) => (Err("Reading Git stopped. Reopen History to try again.".into()), log.stamps),
        };
        log.reading = None;
        log.stamps = stamps;
        let changed = log.read.as_ref() != Some(&read);
        log.read = Some(read);
        tx.wake_after(EVERY);
        return changed;
    }
    if log.read.is_some() {
        if let Some(rest) = log.checked.and_then(|at| EVERY.checked_sub(at.elapsed())) {
            tx.wake_after(rest);
            return false;
        }
        log.checked = Some(Instant::now());
        if !log.stale && stamps(&git_dir(log.read.as_ref(), &root)) == log.stamps {
            tx.wake_after(EVERY);
            return false;
        }
    }
    log.stale = false;
    log.checked = Some(Instant::now());
    let watched = git_dir(log.read.as_ref(), &root);
    let (send, done) = mpsc::channel();
    match sheet_render::workers::spawn_background(move || {
        // Stamps first: a commit made during the read is picked up by the next check.
        let before = stamps(&watched);
        let read = history::read(&root, &folder, &id).map_err(|e| e.to_string());
        let dir = git_dir(Some(&read), &root);
        let before = if dir == watched { before } else { stamps(&dir) };
        let _ = send.send((read, before));
        if let Some(wake) = wake {
            wake();
        }
    }) {
        Ok(()) => log.reading = Some(done),
        Err(e) => log.read = Some(Err(e.to_string())),
    }
    tx.wake_after(Duration::from_millis(100));
    false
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
    let Some(path) = app.db.as_ref().ok().and_then(Db::database_path).map(PathBuf::from) else {
        status(app, "Open a saved library to work with files.".into());
        return;
    };
    start(app, message, move || {
        sheet_render::workers::background_thread();
        Db::open_worker(&path).map_err(|e| e.to_string()).and_then(|db| work(&db))
    });
}

fn start(app: &mut App, message: &'static str, work: impl FnOnce() -> Result<Done, String> + Send + 'static) {
    if app.git_job.is_some() {
        status(app, "Wait for the current action to finish.".into());
        return;
    }
    let (send, done) = mpsc::channel();
    let wake = app.save_wake.clone();
    // Slow disks and Git must leave the shared thumbnail and rendering workers free.
    match std::thread::Builder::new().name("sheet-history".into()).stack_size(8 * 1024 * 1024).spawn(move || {
        let _ = send.send(work());
        if let Some(wake) = wake {
            wake();
        }
    }) {
        Ok(_) => {
            app.git_job = Some(Job { design: app.editor().map(|e| e.design.id.clone()), progress: message, done });
            if app.editor().is_some() && !message.is_empty() {
                status(app, message.into());
            }
        }
        Err(e) => status(app, format!("Could not start that ({e}). Try again.")),
    }
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let Some(job) = &app.git_job else { return poll_log(app, tx) };
    if app.editor().is_some_and(|e| !e.gesture.is_idle()) {
        tx.wake_after(Duration::from_millis(80));
        return false;
    }
    let result = match job.done.try_recv() {
        Ok(done) => done,
        Err(mpsc::TryRecvError::Empty) => {
            if app.save_wake.is_none() {
                tx.wake_after(Duration::from_millis(80));
            }
            return false;
        }
        Err(_) => Err("That stopped unexpectedly. Try again.".into()),
    };
    let current = job.design == app.editor().map(|e| e.design.id.clone());
    app.git_job = None;
    app.uncommitted.stale = true;
    if let Some(dialog) = app.new_branch.as_mut().filter(|d| d.creating) {
        dialog.creating = false;
        match &result {
            Err(message) => {
                dialog.error = Some(message.clone());
                return true;
            }
            Ok(_) => app.new_branch = None,
        }
    }
    if let Ok(Done::Project) = result {
        app.go_home();
        app.with_home(|h, db| h.refresh(db));
        return true;
    }
    if !current {
        if let Err(error) = result {
            status(app, error);
        }
        return true;
    }
    match result {
        Ok(Done::Project) => {}
        Ok(Done::Branches { root, names, anchor }) => branch_menu(app, root, names, anchor),
        Ok(Done::Switched(_)) if app.editor().is_none() => app.with_home(|h, db| h.refresh(db)),
        Ok(Done::Switched(name)) => app.with_editor(|ed, db| {
            ed.reload(db);
            ed.refresh_files(db);
            ed.git.stale = true;
            ed.git.branch_checked = None;
            follow_branch(ed);
            ed.status = Some(if ed.files.as_ref().is_some_and(|f| f.missing) {
                format!("On {name}. This design is not on that branch.")
            } else {
                format!("Switched to {name}.")
            });
            ed.status_seen = None;
        }),
        Ok(Done::Restored { subject, restored }) => app.with_editor(|ed, db| {
            if ed.revision() < restored.revision {
                ed.reload(db);
            }
            ed.git.stale = true;
            ed.set_notice(match restored.kept {
                Some(copy) => notice!("Restored “{{0}}”. Edits Git did not have are in “{{1}}” in your Library.", subject, copy),
                None => notice!("Restored “{{0}}”. Git shows it as an uncommitted change.", subject),
            });
        }),
        Ok(Done::Resolved) => app.with_editor(|ed, db| {
            ed.reload(db);
            ed.refresh_files(db);
            ed.git.stale = true;
            ed.visual_review = None;
            ed.status = Some("Resolved the conflict. Commit to finish the merge.".into());
            ed.status_seen = None;
        }),
        Ok(Done::Saved) => app.with_editor(|ed, db| {
            ed.refresh_files(db);
            ed.status = Some(crate::projects::saved_message(ed));
            ed.status_seen = None;
        }),
        Ok(Done::Compare(view)) => {
            if let Some(ed) = app.editor_mut() {
                ed.status = None;
                ed.visual_review = Some(view);
            }
        }
        Err(message) => status(app, message),
    }
    poll_log(app, tx);
    true
}

pub fn save_files(app: &mut App) {
    run(app, "Saving…", |db| db.sync_projects(sheet_db::repository::projects::Scope::Edits).map(|_| Done::Saved).map_err(|e| e.to_string()));
}

pub fn open_project(app: &mut App, dir: PathBuf) {
    run(app, "Opening project…", move |db| db.open_project(&dir).map(|_| Done::Project).map_err(|e| e.to_string()));
}

/// Shows what `commit` changed: against `before`, the commit under it, or an empty canvas.
pub fn compare_commit(app: &mut App, commit: Commit, before: Option<Commit>) {
    let Some((root, folder, id)) = place(app) else { return };
    run(app, "Comparing…", move |_| {
        let read = |c: &Commit| history::at(&root, &folder, &id, &c.hash).map(side).map_err(|e| e.to_string());
        let (old, name) = match &before {
            Some(c) => (read(c)?, SideName::Git(c.subject.clone())),
            None => (side(None), SideName::Nothing),
        };
        compare([name, SideName::Git(commit.subject.clone())], old, read(&commit)?)
    });
}

/// Shows what changed on the canvas since `commit`.
pub fn compare_now(app: &mut App, commit: Commit) {
    let Some((root, folder, id)) = place(app) else { return };
    let Some(current) = app.editor().map(|e| e.doc.clone()) else { return };
    run(app, "Comparing…", move |db| {
        let path = db.database_path().ok_or("The design library closed.")?.to_owned();
        let images = sheet_render::Images::embedded(Arc::new(move |id| Db::read_asset_at(&path, id).ok().flatten().map(|(_, bytes)| bytes)));
        let old = history::at(&root, &folder, &id, &commit.hash).map(side).map_err(|e| e.to_string())?;
        compare([SideName::Git(commit.subject), SideName::Now], old, (current, images))
    });
}

/// Puts `commit` back on the second press; the first asks.
pub fn restore(app: &mut App, commit: Commit) {
    // Text still being edited is part of the work to confirm replacing.
    app.with_editor(|ed, db| ed.commit_canvas_text(db));
    let Some(ed) = app.editor_mut() else { return };
    if ed.canvas_text.is_some() {
        ed.withdraw_restore();
        return;
    }
    // Read HEAD directly so an external branch switch inside the 1 s poll window cannot slip past.
    let current_branch = ed.files.as_ref().and_then(|f| branch::current(&f.root));
    let Some(confirmed) = ed.press_restore(&commit.hash, current_branch) else { return };
    let id = ed.design.id.clone();
    run(app, "Restoring…", move |db| {
        let restored = db.restore_commit(&id, &confirmed.commit, confirmed.revision, confirmed.branch.as_deref()).map_err(|e| match e {
            // Another client's write or branch switch landed before this restore ran.
            sheet_db::DbError::Conflict { .. } => RESTORE_STALE.into(),
            e => e.to_string(),
        })?;
        Ok(Done::Restored { subject: commit.subject, restored })
    });
}

/// Shows how the design looks with either side of a merge, or settles it when they agree.
pub fn resolve(app: &mut App) {
    let Some(id) = app.editor().map(|e| e.design.id.clone()) else { return };
    run(app, "Reading both sides…", move |db| {
        let conflict = db.conflict(&id).map_err(|e| e.to_string())?;
        if conflict.settled {
            return db.resolve_conflict(&id, &conflict, 0).map(|()| Done::Resolved).map_err(|e| e.to_string());
        }
        let [ours, theirs] = conflict.outcomes.clone().map(|s| side(Some(s)));
        let mut done = compare(conflict.names.clone().map(SideName::Git), ours, theirs)?;
        if let Done::Compare(view) = &mut done {
            view.conflict = Some(Arc::new(conflict));
        }
        Ok(done)
    });
}

fn keep(app: &mut App, side: usize) {
    app.with_editor(|ed, db| ed.commit_canvas_text(db));
    let Some((id, conflict)) = app.editor().and_then(|e| Some((e.design.id.clone(), e.visual_review.as_ref()?.conflict.clone()?))) else { return };
    run(app, "Resolving…", move |db| db.resolve_conflict(&id, &conflict, side).map(|()| Done::Resolved).map_err(|e| e.to_string()));
}

/// Git usually answers within a frame or two; past this the menu opens when it does.
const MENU_WAIT: Duration = Duration::from_millis(60);

/// Opens the branch menu at `anchor` once Git has listed the branches.
pub fn pick_branch(app: &mut App, anchor: &'static str) {
    let (Some(root), _) = crate::breadcrumb::checkout(app) else { return };
    if app.git_job.is_some() {
        return status(app, "Wait for the current action to finish.".into());
    }
    start(app, "", move || {
        sheet_render::workers::interactive_thread();
        let names = branch::list(&root).map_err(|e| e.to_string())?;
        Ok(Done::Branches { root, names, anchor })
    });
    let Some(answer) = app.git_job.as_ref().and_then(|job| job.done.recv_timeout(MENU_WAIT).ok()) else { return };
    app.git_job = None;
    match answer {
        Ok(Done::Branches { root, names, anchor }) => branch_menu(app, root, names, anchor),
        Ok(_) => {}
        Err(message) => status(app, message),
    }
}

fn branch_menu(app: &mut App, root: PathBuf, names: Vec<String>, anchor: &'static str) {
    let (_, current) = crate::breadcrumb::checkout(app);
    let picked = names.clone();
    let here = root.clone();
    let mut menu = Menu::new(anchor, move |app, id, tx| {
        if id == "new" {
            app.new_branch = Some(NewBranch { root: here.clone(), name: TextEdit::new(""), error: None, creating: false });
            return tx.focus("new-branch/name", true);
        }
        let Some(name) = id.strip_prefix("branch/").and_then(|i| i.parse::<usize>().ok()).and_then(|i| picked.get(i)).cloned() else { return };
        if crate::breadcrumb::checkout(app).1.as_ref() == Some(&name) {
            return;
        }
        app.with_editor(|ed, db| ed.commit_canvas_text(db));
        let root = root.clone();
        run(app, "Switching branch…", move |db| {
            db.switch_branch(&root, &name).map_err(|e| e.to_string())?;
            Ok(Done::Switched(name))
        });
    });
    for (i, name) in names.into_iter().enumerate() {
        let on = current.as_ref() == Some(&name);
        menu = menu.item(Item::new(format!("branch/{i}"), name).icon(&solid::GIT_BRANCH).checked(on));
    }
    app.open_menu(menu.separator().item(Item::new("new", tr!("New Branch…")).icon(&solid::PLUS)));
}

pub struct NewBranch {
    root: PathBuf,
    pub(crate) name: TextEdit,
    error: Option<String>,
    creating: bool,
}

fn create_branch(app: &mut App) {
    let Some(dialog) = &mut app.new_branch else { return };
    // Git has no spaces in branch names; people type them.
    let name = dialog.name.text.split_whitespace().collect::<Vec<_>>().join("-");
    if name.is_empty() || app.git_job.is_some() {
        return;
    }
    dialog.error = None;
    dialog.creating = true;
    let root = dialog.root.clone();
    start(app, "", move || branch::create(&root, &name).map(|()| Done::Switched(name)).map_err(|e| e.to_string()));
}

pub fn new_branch(t: &Theme, dialog: &NewBranch) -> El {
    let close = |app: &mut App| app.new_branch = None;
    let name = text_input(&dialog.name, ty::SM)
        .key("new-branch/name")
        .w_full()
        .color(t.ink)
        .label(tr!("Branch name"))
        .on_edit(|s: &mut App| match s.new_branch.as_mut() {
            Some(dialog) => &mut dialog.name,
            None => &mut s.scratch,
        })
        .on_submit(|app: &mut App, _: &mut Tx| create_branch(app));
    let content = col()
        .w(340.)
        .padding(20.)
        .gap(14.)
        .child(label(tr!("New Branch"), ty::HEADING, t.ink))
        .child(field_input(t, name, "new-branch/name").h(34.))
        .children(dialog.error.as_ref().map(|e| label(crate::i18n::message(e), ty::SM, t.destructive).key("new-branch/error").wrap().w_full()))
        .child(
            row()
                .w_full()
                .justify_end()
                .gap(8.)
                .child(secondary(t, "new-branch/cancel", tr!("Cancel")).on_press(close))
                .child(primary(t, "new-branch/create", tr!("Create")).on_press(create_branch)),
        );
    modal(t, "new-branch", content, |_| {}).role("dialog").label(tr!("New Branch")).modal(false, close)
}

fn place(app: &App) -> Option<(PathBuf, String, String)> {
    let ed = app.editor()?;
    let files = ed.files.as_ref()?;
    Some((files.root.clone(), files.folder.clone()?, ed.design.id.clone()))
}

type Side = (Arc<Document>, sheet_render::Images);

fn side(snapshot: Option<Snapshot>) -> Side {
    match snapshot {
        Some(s) => (Arc::new(s.document), sheet_render::Images::embedded(Arc::new(move |id| s.assets.get(id).map(|(_, bytes)| bytes.to_vec())))),
        None => (Arc::new(Document::empty("empty", "", 0.)), sheet_render::Images::embedded(Arc::new(|_| None))),
    }
}

enum SideName {
    Git(String),
    Nothing,
    Now,
}

impl SideName {
    fn shown(&self) -> &str {
        match self {
            SideName::Git(name) => name,
            SideName::Nothing => tr!("Nothing yet"),
            SideName::Now => tr!("Now"),
        }
    }
}

fn compare(names: [SideName; 2], (a, old_images): Side, (b, new_images): Side) -> Result<Done, String> {
    let diff = a.diff(&b);
    let records = diff.added + diff.removed + diff.changed;
    let result = review::compare(a, &old_images, b, &new_images).map_err(|e| e.to_string())?;
    let mut view = VisualReview { names, records, result, at: 0, pictures: [None, None], conflict: None };
    view.show(0)?;
    Ok(Done::Compare(view))
}

pub struct VisualReview {
    names: [SideName; 2],
    records: i64,
    result: review::Comparison,
    at: usize,
    pictures: [Option<Pixels>; 2],
    /// Set when the two sides are the ways to finish a merge.
    conflict: Option<Arc<Conflict>>,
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

fn keep_button(t: &Theme, view: &VisualReview, side: usize) -> El {
    let name = tr!("Keep {{0}}", view.names[side].shown());
    primary(t, if side == 0 { "conflict/ours" } else { "conflict/theirs" }, name).max_w(260.).on_press(move |app: &mut App| keep(app, side))
}

pub fn dialog(t: &Theme, view: &VisualReview, window: (f32, f32)) -> El {
    let total = view.result.changes.len();
    let title = if view.conflict.is_some() { tr!("Resolve Conflict") } else { tr!("Compare") };
    let summary = tr!("{{0}} change{{1}} · {{2}} frame{{3}}", view.records, if view.records == 1 { "" } else { "s" }, total, if total == 1 { "" } else { "s" });
    let mut panel = col()
        .key("visual/content")
        .role("dialog")
        .label(tr!("Compare designs"))
        .modal(true, dismiss)
        .size((window.0 - 48.).clamp(300., 1060.), (window.1 - 64.).clamp(240., 740.))
        .padding(18.)
        .gap(14.);
    let mut heading = row()
        .w_full()
        .items_center()
        .gap(8.)
        .child(icon("split-diff", 17., t.muted_fg))
        .child(label(title, ty::TITLE, t.ink))
        .child(label(summary, ty::SM, t.muted_fg).truncate().min_w(0.).grow(1.));
    if total > 1 {
        let start = view.at == 0;
        let end = view.at + 1 == total;
        heading = heading
            .child(
                icon_button(t, "visual/prev", "chevron-left", tr!("Previous frame"))
                    .disabled(start)
                    .opacity(if start { 0.4 } else { 1. })
                    .on_press(|a: &mut App| step(a, -1)),
            )
            .child(label(format!("{} / {total}", view.at + 1), ty::MONO_XS, t.muted_fg))
            .child(
                icon_button(t, "visual/next", "chevron-right", tr!("Next frame"))
                    .disabled(end)
                    .opacity(if end { 0.4 } else { 1. })
                    .on_press(|a: &mut App| step(a, 1)),
            );
    }
    panel = panel.child(heading.child(icon_button(t, "visual/close", "close", tr!("Close comparison")).on_press(dismiss)));
    if let Some(change) = view.result.changes.get(view.at) {
        let mut pair = row().w_full().min_h(0.).grow(1.).gap(12.);
        for (i, side) in [tr!("Before"), tr!("After")].into_iter().enumerate() {
            let canvas = el().w_full().min_h(0.).grow(1.).radius(9.).fill(t.well).center();
            let canvas = match &view.pictures[i] {
                Some(pixels) => canvas.pixels_fit(pixels, rune::SurfaceFit::Fit),
                None => canvas.child(label(tr!("Absent"), ty::SM, t.muted_fg)),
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
                            .children(view.conflict.is_none().then(|| label(side, ty::SM, t.muted_fg)))
                            .child(label(view.names[i].shown().to_owned(), ty::MEDIUM, t.ink).truncate().min_w(0.).grow(1.)),
                    )
                    .child(canvas)
                    .children(view.conflict.is_some().then(|| row().w_full().justify_center().child(keep_button(t, view, i)))),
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
                .child(label(tr!("No visible frame changes"), ty::MEDIUM, t.ink))
                .child(label(format!("{}  →  {}", view.names[0].shown(), view.names[1].shown()), ty::SM, t.muted_fg).truncate().max_w(window.0 * 0.6))
                .children(view.conflict.is_some().then(|| row().pt(8.).gap(8.).child(keep_button(t, view, 0)).child(keep_button(t, view, 1)))),
        );
    }
    if view.result.incomplete {
        panel = panel.child(label(tr!("Some images were unavailable offline. Check the original design."), ty::SM, t.muted_fg).wrap().w_full());
    }
    modal(t, "visual", panel, dismiss)
}
