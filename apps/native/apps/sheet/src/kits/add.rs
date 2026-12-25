//! The "Add a UI kit" sheet: shadcn's public directory, searchable, and a field that also takes
//! a registry link or the `npx shadcn add` line a kit's page shows.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

use rune::{El, ScrollSpec, TextEdit, Tx, col, el, row, text_input};
use sheet_kits::Kit;
use sheet_kits::{FETCH, Listing};

use super::Kits;
use crate::App;
use crate::theme::{Theme, ty};
use crate::widgets::{field_input, icon_button, label, modal, primary, secondary};

const ROW: f32 = 56.0;

#[derive(Default)]
pub struct Adding {
    dialog: Option<Dialog>,
    directory: Option<Result<&'static [Listing], String>>,
    looking: Option<Receiver<Result<&'static [Listing], String>>>,
    job: Option<Job>,
}

struct Dialog {
    query: TextEdit,
    error: Option<String>,
}

struct Job {
    /// What was asked for, as the row that asked shows it.
    input: String,
    name: String,
    progress: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    result: Receiver<Result<Kit, String>>,
}

impl Adding {
    /// Whether the dialog is up, which keeps canvas shortcuts off.
    pub fn showing(&self) -> bool {
        self.dialog.is_some()
    }

    #[cfg(test)]
    pub fn show(&mut self) {
        self.dialog = Some(Dialog { query: TextEdit::new(""), error: None });
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn open(s: &mut App) {
    let adding = &mut s.kits.adding;
    adding.dialog = Some(Dialog { query: TextEdit::new(""), error: None });
    if !matches!(adding.directory, Some(Ok(_))) && adding.looking.is_none() {
        let (send, looking) = channel();
        adding.looking = Some(looking);
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || send.send(sheet_kits::registry::directory()));
        #[cfg(target_arch = "wasm32")]
        crate::web::kit_directory(s, send);
    }
}

/// Reads and draws the kit in the background, reporting thousandths of the way there.
#[cfg(not(target_arch = "wasm32"))]
fn make(s: &App, asked: String, at: Arc<AtomicU32>, halt: Arc<AtomicBool>, send: Sender<Result<Kit, String>>) {
    let Some(store) = s.kits.store.clone() else {
        let _ = send.send(Err("This library is not saved to disk, so it cannot keep a kit.".into()));
        return;
    };
    std::thread::spawn(move || {
        let made = store.add(&asked, true, &|share| {
            at.store((share * 1000.0) as u32, Ordering::Relaxed);
            !halt.load(Ordering::Relaxed)
        });
        // Nobody listens once the sheet has closed.
        let _ = send.send(made);
    });
}

/// The desktop does the work and does not say how far along it is.
#[cfg(target_arch = "wasm32")]
fn make(s: &App, asked: String, _: Arc<AtomicU32>, _: Arc<AtomicBool>, send: Sender<Result<Kit, String>>) {
    crate::web::add_kit(s, asked, send);
}

fn close(s: &mut App) {
    s.kits.adding.dialog = None;
    s.kits.adding.job = None;
}

impl Adding {
    /// A snapshot draws once, so it waits for the directory.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn settle(&mut self) {
        if let Some(looking) = self.looking.take() {
            self.directory = looking.recv().ok();
        }
    }
}

fn display(name: &str) -> &str {
    name.trim_start_matches('@')
}

fn start(s: &mut App, input: String, name: String) {
    let (send, result) = channel();
    let (progress, stop) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicBool::new(false)));
    make(s, input.clone(), progress.clone(), stop.clone(), send);
    if let Some(d) = &mut s.kits.adding.dialog { d.error = None }
    s.kits.adding.job = Some(Job { input, name, progress, stop, result });
}

pub fn update(s: &mut App) {
    let kit = s.kits.kit();
    open(s);
    start(s, kit.url.clone(), kit.name.clone());
}

fn submit(s: &mut App) {
    let Some(dialog) = &s.kits.adding.dialog else { return };
    if s.kits.adding.job.is_some() { return }
    let text = dialog.query.text.trim().to_owned();
    if text.is_empty() { return }
    if let Some(only) = direct(&text) {
        start(s, only.clone(), only);
    } else if let [first, ..] = found(&s.kits.adding, &text).as_slice() {
        start(s, first.name.clone(), display(&first.name).to_owned());
    }
}

/// The text when it is an address or an install line rather than a search.
fn direct(text: &str) -> Option<String> {
    (text.contains("://") || text.contains("shadcn") && text.contains(' ') || text.contains('/') || (text.contains('.') && !text.contains(' '))).then(|| text.to_owned())
}

fn found(adding: &Adding, query: &str) -> Vec<&'static Listing> {
    let Some(Ok(list)) = &adding.directory else { return Vec::new() };
    let query = query.trim().trim_start_matches('@').to_lowercase();
    let mut hits: Vec<_> = list.iter().filter(|l| query.is_empty() || l.name.to_lowercase().contains(&query) || l.description.to_lowercase().contains(&query)).collect();
    // The kit somebody typed the name of comes before the ones that mention it.
    hits.sort_by_key(|l| !l.name.to_lowercase().contains(&query));
    hits
}

pub fn poll(s: &mut App, tx: &mut Tx) -> bool {
    let adding = &mut s.kits.adding;
    let mut changed = false;
    if let Some(looking) = &adding.looking {
        match looking.try_recv() {
            Ok(list) => { adding.directory = Some(list); adding.looking = None; changed = true }
            Err(TryRecvError::Disconnected) => { adding.looking = None; changed = true }
            Err(TryRecvError::Empty) => tx.wake_after(Duration::from_millis(80)),
        }
    }
    let Some(job) = &adding.job else { return changed };
    match job.result.try_recv() {
        Err(TryRecvError::Empty) => {
            tx.wake_after(Duration::from_millis(80));
            return true;
        }
        Err(TryRecvError::Disconnected) => {
            adding.job = None;
            if let Some(d) = &mut adding.dialog { d.error = Some("The kit could not be read. Try again.".into()) }
        }
        Ok(Err(e)) => {
            adding.job = None;
            if let Some(d) = &mut adding.dialog { d.error = Some(e) }
        }
        Ok(Ok(kit)) => {
            close(s);
            let message = format!("Added {}. {} components are ready to use.", kit.name, kit.items.len());
            s.kits.added(kit);
            if let Some(e) = s.editor_mut() {
                e.status = Some(message);
            }
        }
    }
    true
}

fn progress(t: &Theme, job: &Job) -> El {
    let name = label(tr!("Adding {{0}}", job.name), ty::MEDIUM, t.ink).truncate().min_w(0.0);
    if crate::LINKED {
        return row().w_full().items_center().gap(8.0).child(name).child(label(tr!("This takes a few seconds."), ty::SM, t.muted_fg).grow(1.0));
    }
    let share = job.progress.load(Ordering::Relaxed) as f32 / 1000.0;
    let stage = if share < FETCH { tr!("Downloading components") } else { tr!("Drawing components") };
    col().w_full().gap(8.0)
        .child(row().w_full().items_center().gap(8.0)
            .child(name)
            .child(label(stage, ty::SM, t.muted_fg).grow(1.0))
            .child(secondary(t, "kits/stop", tr!("Stop")).on_press(|s: &mut App| s.kits.adding.job = None)))
        .child(el().key("kits/progress").w_full().h(4.0).radius(2.0).clip_rounded(2.0).fill(t.ink.alpha(0.10)).role("progressbar").label(stage)
            .range_value(f64::from(share) * 100.0, 0.0, 100.0)
            .child(el().w((WIDTH - 40.0) * share.max(0.02)).h(4.0).radius(2.0).fill(t.accent_fill)))
}

const WIDTH: f32 = 520.0;

fn listing(t: &Theme, kits: &Kits, l: &'static Listing) -> El {
    let name = display(&l.name);
    let busy = kits.adding.job.as_ref().is_some_and(|j| j.input == l.name);
    let had = kits.has(name);
    let count = l.ranking.as_ref().and_then(|r| r.item_count);
    let title = row().w_full().gap(6.0).items_center()
        .child(label(name.to_owned(), ty::MEDIUM, t.ink))
        .children(count.map(|n| label(tr!("{{0}} items", n), ty::XS, t.muted_fg)));
    let end = if had {
        row().gap(12.0).items_center()
            .child(row().gap(4.0).items_center().child(crate::icons::icon("check", 13.0, t.success)).child(label(tr!("Added"), ty::SM, t.muted_fg)))
            .children((name != sheet_kits::DEFAULT).then(|| secondary(t, &format!("kits/remove/{name}"), tr!("Remove")).label(tr!("Remove {{0}}", name))
                .on_press(move |s: &mut App| super::remove(s, name))))
    } else if busy {
        label(tr!("Adding…"), ty::SM, t.muted_fg).pr(6.0)
    } else {
        let add = secondary(t, &format!("kits/add/{name}"), tr!("Add")).label(tr!("Add {{0}}", name));
        if kits.adding.job.is_some() { add.opacity(0.45).inert() } else {
            add.on_press(move |s: &mut App| start(s, l.name.clone(), display(&l.name).to_owned()))
        }
    };
    row().w_full().h(ROW).px(20.0).gap(12.0).items_center()
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(title).child(label(l.description.clone(), ty::SM, t.muted_fg).truncate()))
        .child(end)
}

pub fn add_dialog(t: &Theme, kits: &Kits) -> Option<El> {
    let adding = &kits.adding;
    let dialog = adding.dialog.as_ref()?;
    let query = dialog.query.text.trim().to_owned();
    let head = col().w_full().px(20.0).pt(18.0).pb(14.0).gap(12.0)
        .child(row().w_full().items_start()
            .child(col().grow(1.0).min_w(0.0).gap(3.0)
                .child(label(tr!("Add a UI kit"), ty::TITLE, t.ink))
                .child(label(tr!("Pick a library, and its components become layers you can edit."), ty::SM, t.muted_fg).wrap().w_full()))
            .child(icon_button(t, "kits/close", "close", tr!("Close")).on_press(close)))
        .child(field_input(t, text_input(&dialog.query, ty::SM).key("kits/find").single_line().autofocus().w_full().color(t.ink)
            .placeholder(tr!("Search kits, or paste a registry link"), t.muted_fg).label(tr!("Search kits, or paste a registry link"))
            .on_edit(|s: &mut App| match &mut s.kits.adding.dialog { Some(d) => &mut d.query, None => &mut s.scratch })
            .on_submit(|s: &mut App, _: &mut Tx| submit(s)), "kits/find").h(34.0));
    let note = |text: String, ink| label(text, ty::SM, ink).wrap().w_full().px(20.0).py(12.0);
    let hits = found(adding, &query);
    let list = if let Some(link) = direct(&query) {
        col().w_full().px(20.0).py(8.0).gap(10.0).items_start()
            .child(label(tr!("Sheet reads the registry at this link and adds what it can draw."), ty::SM, t.muted_fg).wrap().w_full())
            .child(if adding.job.is_some() { el() } else { primary(t, "kits/add-link", tr!("Add from link")).on_press(move |s: &mut App| start(s, link.clone(), link.clone())) })
    } else if let Some(Err(e)) = &adding.directory {
        note(e.clone(), t.destructive)
    } else if adding.directory.is_none() {
        note(tr!("Loading shadcn’s directory…").into(), t.muted_fg)
    } else if hits.is_empty() {
        note(tr!("No kit matches. Paste the kit’s registry link to add it.").into(), t.muted_fg)
    } else {
        let (count, keys) = (hits.len(), hits.clone());
        col().w_full().growth(rune::GrowthSpec::default()).virtual_rows(count, ROW,
            move |_: &App, i| std::borrow::Cow::Owned(format!("kits/listing/{}", keys[i].name)),
            move |s: &App, i| listing(&s.view_theme.get(), &s.kits, hits[i]),
        ).virtual_rows_version((&query, adding.job.as_ref().map(|j| j.input.clone()), kits.kits.len(), t.dark))
    };
    let mut panel = col().w(WIDTH).h(560.0).child(head).child(el().w_full().h(1.0).fill(t.line))
        .child(col().key(format!("kits/directory/{query}")).w_full().grow(1.0).min_h(0.0).py(6.0).scroll(ScrollSpec::default()).child(list));
    if let Some(job) = &adding.job {
        panel = panel.child(col().w_full().px(20.0).py(14.0).border_sides([1.0, 0.0, 0.0, 0.0], t.line).child(progress(t, job)));
    } else if let Some(error) = &dialog.error {
        panel = panel.child(col().w_full().px(20.0).py(14.0).border_sides([1.0, 0.0, 0.0, 0.0], t.line)
            .child(label(crate::i18n::message(error), ty::SM, t.destructive).key("kits/error").wrap().w_full()));
    }
    Some(modal(t, "kits/add-dialog", panel, |_| {}).role("dialog").label(tr!("Add a UI kit")).modal(false, close))
}
