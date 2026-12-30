//! Design imports decode, plan, apply and prepare the page on workers. The editor
//! only installs the completed revision; progress never exposes a partial import.

mod files;

use files::FileKind;
use std::collections::BTreeMap;
#[cfg(any(test, not(target_arch = "wasm32")))]
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc::{self, Receiver, TryRecvError}};
use rune::time::Instant;

use rune::{El, FileHandle, TextEdit, Tx, col, row, text_input};
use sheet_db::{Applied, Db, ImportAsset};
use sheet_figma::{FigmaImport, FileLink, Placement};
use sheet_model::{Document, NodeId, Transaction};

use crate::editor::Editor;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, field_input, ghost, import_modal, label, primary, secondary};
use crate::{App, Screen};

#[derive(Clone)]
enum Destination {
    Pages,
    Selection {
        page: Option<NodeId>,
        origin: [f32; 2],
    },
}

enum Source {
    Clipboard(String),
    Files(FileKind, Vec<FileHandle>),
    Link(FileLink, String),
    #[cfg(not(target_arch = "wasm32"))]
    Paper(sheet_paper::file::FileLink),
}

#[derive(Clone, Copy, PartialEq)]
enum Format { Figma, Paper, Sketch, Penpot }

impl Format {
    fn name(self) -> &'static str {
        match self {
            Self::Figma => "Figma",
            Self::Paper => "Paper",
            Self::Sketch => "Sketch",
            Self::Penpot => "Penpot",
        }
    }

    fn logo(self) -> &'static rune::Icon {
        use crate::icons::imports;
        match self {
            Self::Figma => &imports::FIGMA,
            Self::Paper => &imports::PAPER,
            Self::Sketch => &imports::SKETCH,
            Self::Penpot => &imports::PENPOT,
        }
    }

    fn reading(self) -> &'static str {
        match self {
            Self::Figma => "Reading Figma data…",
            Self::Paper => "Reading Paper data…",
            Self::Sketch => "Reading Sketch data…",
            Self::Penpot => "Reading Penpot data…",
        }
    }
}

enum Decoded {
    Figma(Box<FigmaImport>),
    Sketch(sheet_sketch::SketchImport),
    Penpot(sheet_penpot::PenpotImport),
    #[cfg(not(target_arch = "wasm32"))]
    Paper(sheet_paper::file::PaperFile),
}

impl Decoded {
    fn figma(import: FigmaImport) -> Self { Self::Figma(Box::new(import)) }

    fn name(&self) -> Option<&str> {
        match self {
            Self::Figma(file) => file.name(),
            Self::Sketch(file) => file.name(),
            Self::Penpot(file) => file.file_name(),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Paper(file) => Some(&file.name),
        }
    }

    fn apply(&self, db: &Db, target: &Target, into: &Destination, images: &sheet_render::Images, progress: &SharedProgress) -> Result<Completed, String> {
        match self {
            Self::Figma(file) => apply_figma(db, target, file, into, images, progress),
            Self::Sketch(file) => save_import(db, target, images, progress, Format::Sketch, |doc| {
                file.plan(doc, sheet_sketch::Placement::Pages).map(Prepared::from)
            }),
            Self::Penpot(file) => save_import(db, target, images, progress, Format::Penpot, |doc| {
                file.plan(doc, sheet_penpot::Placement::Pages).map(Prepared::from)
            }),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Paper(file) => {
                let pictures = std::cell::OnceCell::new();
                save_import(db, target, images, progress, Format::Paper, |doc| {
                    let plan = file.plan(doc)?;
                    let fetched = pictures.get_or_init(|| {
                        if !plan.pictures.is_empty() { set_progress(progress, "Getting pictures from Paper…", 0, 0); }
                        crate::paper_import::file_pictures(&plan.pictures)
                    });
                    Ok(crate::paper_import::prepare(plan, fetched))
                })
            }
        }
    }
}

#[derive(Default)]
pub struct Report {
    pub summary: String,
    pub details: Vec<String>,
    pub advisories: Vec<String>,
    pub file_names: Vec<String>,
    pub component_links: bool,
}

impl Report {
    /// Walk the committed roots so linked instances and styled runs are included,
    /// without reporting unrelated fonts already in the destination design.
    fn check_fonts(&mut self, doc: &Document, roots: &[NodeId]) {
        use sheet_render::fonts;

        let index = doc.index();
        let mut pending = roots.iter().rev().collect::<Vec<_>>();
        let mut families = BTreeMap::new();
        let vars = doc.variables().into_iter().map(|(name, value)| (format!("--{name}"), value.into())).collect();
        while let Some(id) = pending.pop() {
            pending.extend(index.children(id).iter().rev());
            let Some(stack) = doc.element(id).and_then(|e| e.styles.get("font-family")) else { continue };
            let Some(stack) = sheet_css::cascade::substitute(stack, &vars, 0) else { continue };
            let Some(first) = sheet_css::tokens::split_top(&stack, ',').first().copied() else { continue };
            let family = first.trim().trim_matches(['"', '\'']).trim();
            if !family.is_empty() {
                families.entry(family.to_ascii_lowercase()).or_insert_with(|| (family.to_owned(), stack.clone()));
            }
        }

        let mut missing = 0;
        let mut fallbacks = BTreeMap::<Option<String>, Vec<String>>::new();
        for (name, stack) in families.into_values() {
            if fonts::family_info(&name).is_some() { continue; }
            // Use the same sample as checkFonts. System aliases can resolve
            // without a catalog entry, and the fallback varies by platform.
            let face = fonts::sample(&stack, 400, false, "Aa09").into_iter().next();
            if face.as_ref().is_some_and(|f| !f.substituted) { continue; }
            fallbacks.entry(face.map(|f| f.family)).or_default().push(name);
            missing += 1;
        }
        if missing == 0 { return; }
        let noun = if missing == 1 { "family" } else { "families" };
        self.summary.push_str(&format!(" {missing} missing font {noun}."));
        let notes = fallbacks.into_iter().map(|(fallback, names)| {
            let names = names.join(", ");
            match fallback {
                Some(face) => format!("Sheet uses {face} in place of {names}."),
                None => format!("Sheet couldn't find {names}."),
            }
        });
        let help = "Install the missing fonts and restart Sheet. Use checkFonts to verify availability.";
        self.details.splice(..0, notes.chain([help.to_owned()]));
    }
}

#[derive(Default)]
pub struct ImportState {
    job: Option<Job>,
    pub link_dialog: Option<LinkDialog>,
    pub review: Option<crate::relink::Dialog>,
}

pub struct LinkDialog {
    format: Format,
    url: TextEdit,
    token: TextEdit,
    error: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Target {
    design: String,
}

impl Target {
    pub(crate) fn of(editor: &Editor) -> Self {
        Self {
            design: editor.design.id.clone(),
        }
    }

    pub(crate) fn is(&self, editor: &Editor) -> bool {
        editor.design.id == self.design
    }
}

impl ImportState {
    pub fn is_importing(&self) -> bool { self.job.is_some() || self.review.as_ref().is_some_and(crate::relink::Dialog::saving) }

}

#[derive(Clone, Debug, Default, PartialEq)]
struct Progress {
    stage: &'static str,
    completed: usize,
    total: usize,
}

type SharedProgress = Arc<Mutex<Progress>>;

fn set_progress(progress: &SharedProgress, stage: &'static str, completed: usize, total: usize) {
    *progress.lock().unwrap_or_else(|error| error.into_inner()) = Progress { stage, completed, total };
}

struct Completed {
    /// The revision and document the import was applied to.
    base: (i64, Arc<sheet_model::Document>),
    revision: i64,
    document: Arc<sheet_model::Document>,
    inverse: Transaction,
    root: NodeId,
    report: Report,
    assets: bool,
    display: crate::editor::ImportDisplay,
}

struct Job {
    format: Format,
    applying: Option<Receiver<Result<Completed, String>>>,
    progress: SharedProgress,
    names: Vec<String>,
    started: Instant,
    /// Only the file that created this target may archive it on failure.
    created_name: Option<String>,
    target: Option<Target>,
    into: Destination,
    receiver: Receiver<(Option<String>, Result<Decoded, String>)>,
    received: bool,
    imported: usize,
    revisions: Vec<i64>,
    failures: usize,
    reports: Vec<String>,
    advisories: Vec<String>,
}

#[cfg(not(target_arch = "wasm32"))]
fn own_thread(work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    std::thread::Builder::new().name("sheet-design-import".into()).spawn(move || {
        sheet_render::workers::background_thread();
        work();
    }).map(|_| ())
}

#[cfg(target_arch = "wasm32")]
use sheet_render::workers::spawn_background as own_thread;

impl App {
    pub fn paste_figma(&mut self, html: String) {
        let Some(editor) = self.editor() else { return };
        let origin = editor.to_page([editor.viewport[2] * 0.35, editor.viewport[3] * 0.35]);
        self.start_import(
            Source::Clipboard(html),
            Destination::Selection {
                page: editor.page.clone(),
                origin,
            },
        );
    }

    pub fn show_figma_link_dialog(&mut self, tx: &mut Tx) {
        self.show_link_dialog(Format::Figma, tx);
    }

    pub fn show_paper_link_dialog(&mut self, tx: &mut Tx) {
        if !crate::LINKED { self.show_link_dialog(Format::Paper, tx); }
    }

    fn show_link_dialog(&mut self, format: Format, tx: &mut Tx) {
        if self.import_blocked() { return; }
        if self.figma_import.link_dialog.as_ref().is_none_or(|d| d.format != format) {
            let mut token = TextEdit::new("");
            token.set_secure(true);
            self.figma_import.link_dialog = Some(LinkDialog {
                format,
                url: TextEdit::new(""),
                token,
                error: None,
            });
        }
        tx.focus(if format == Format::Paper { "paper/url" } else { "figma/url" }, true);
    }

    fn submit_link(&mut self, tx: &mut Tx) {
        let Some(dialog) = self.figma_import.link_dialog.as_mut() else {
            return;
        };
        #[cfg(not(target_arch = "wasm32"))]
        if dialog.format == Format::Paper {
            match sheet_paper::file::file_link(&dialog.url.text) {
                Ok(link) => {
                    self.figma_import.link_dialog = None;
                    self.start_import(Source::Paper(link), Destination::Pages);
                }
                Err(error) => {
                    dialog.error = Some(error);
                    tx.focus("paper/url", true);
                }
            }
            return;
        }
        let link = match sheet_figma::file_link(&dialog.url.text) {
            Ok(link) => link,
            Err(error) => {
                dialog.error = Some(error);
                tx.focus("figma/url", true);
                return;
            }
        };
        let entered = dialog.token.text.trim();
        let token = if entered.is_empty() {
            configured_token()
        } else {
            Some(entered.to_owned())
        };
        let Some(token) = token else {
            dialog.error = Some("Enter a Figma personal access token to continue.".into());
            tx.focus("figma/token", true);
            return;
        };
        self.figma_import.link_dialog = None;
        self.start_import(Source::Link(link, token), Destination::Pages);
    }

    fn start_import(&mut self, source: Source, into: Destination) {
        self.start_import_at(source, into, self.editor().map(Target::of));
    }

    fn start_import_at(&mut self, source: Source, into: Destination, target: Option<Target>) {
        if self.import_blocked() { return; }
        if self.editor().is_some_and(|editor| !editor.gesture.is_idle()) {
            self.import_error("Finish the current edit before importing.".into());
            return;
        }
        let format = match &source {
            #[cfg(not(target_arch = "wasm32"))]
            Source::Paper(_) => Format::Paper,
            Source::Files(kind, _) => kind.format(),
            Source::Link(..) | Source::Clipboard(_) => Format::Figma,
        };
        let names = match &source {
            #[cfg(not(target_arch = "wasm32"))]
            Source::Paper(_) => vec![tr!("Paper link").into()],
            Source::Files(_, files) => files.iter().map(|file| file.name().to_owned()).collect(),
            Source::Clipboard(_) => vec!["Figma clipboard".into()],
            Source::Link(..) => vec!["Figma link".into()],
        };
        // A page reads every file before the next poll takes the first.
        let (sender, receiver) = mpsc::sync_channel(if crate::LINKED { names.len() } else { 1 });
        let worker = match source {
            #[cfg(not(target_arch = "wasm32"))]
            Source::Paper(link) => own_thread(move || {
                let _ = sender.send((None, sheet_paper::file::fetch(&link).map(Decoded::Paper)));
            }),
            Source::Clipboard(html) => sheet_render::workers::spawn_background(move || {
                let _ = sender.send((None, sheet_figma::from_clipboard(&html).map(Decoded::figma)));
            }),
            Source::Files(kind, files) => own_thread(move || {
                for file in files {
                    let imported = sheet_render::workers::background(|| kind.read(&file));
                    if sender.send((Some(file.name().to_owned()), imported)).is_err() {
                        break;
                    }
                }
            }),
            Source::Link(link, token) => own_thread(move || {
                let _ = sender.send((None, sheet_figma::fetch(&link, &token).map(Decoded::figma)));
            }),
        };
        match worker {
            Ok(_) => {
                self.figma_import.job = Some(Job {
                    format,
                    applying: None,
                    progress: Default::default(),
                    names,
                    started: Instant::now(),
                    created_name: None,
                    target,
                    into,
                    receiver,
                    received: false,
                    imported: 0,
                    revisions: Vec::new(),
                    failures: 0,
                    reports: Vec::new(),
                    advisories: Vec::new(),
                });
                if let Some(editor) = self.editor_mut() {
                    editor.status = Some(format.reading().into());
                    editor.figma_report = None;
                } else if let Screen::Home(home) = &mut self.screen {
                    home.error = None;
                }
            }
            Err(err) => self.import_error(tr!("Couldn’t start the import ({{0}}).", err)),
        }
    }

    fn import_blocked(&mut self) -> bool {
        let reason = if self.figma_import.job.is_some() {
            "An import is already running."
        } else if self.figma_import.is_importing() {
            "Wait for the component links to finish saving, then import again."
        } else {
            return false;
        };
        self.import_error(reason.into());
        true
    }

    fn import_error(&mut self, reason: String) {
        match &mut self.screen {
            Screen::Editor(editor) => {
                editor.status = Some(reason.clone());
                editor.figma_report = Some(Report {
                    summary: reason,
                    details: Vec::new(),
                    ..Default::default()
                });
            }
            Screen::Home(home) => home.error = Some(reason),
        }
    }

    pub fn poll_figma_import(&mut self, tx: &mut Tx) -> bool {
        let Some(job) = &mut self.figma_import.job else {
            return false;
        };
        if let Some(receiver) = &job.applying {
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => {
                    tx.wake_after(std::time::Duration::from_millis(80));
                    return true;
                }
                Err(TryRecvError::Disconnected) => Err("The import worker stopped. Check the saved design before importing again.".into()),
            };
            let Some(mut job) = self.figma_import.job.take() else { return false };
            job.applying = None;
            self.finish_import_apply(&mut job, result);
            self.figma_import.job = Some(job);
            tx.wake_after(std::time::Duration::from_millis(80));
            return true;
        }
        if matches!((&self.screen, &job.target), (Screen::Editor(editor), Some(target))
            if editor.design.id == target.design && !editor.gesture.is_idle())
        {
            tx.wake_after(std::time::Duration::from_millis(80));
            return false;
        }
        let result = match job.receiver.try_recv() {
            Ok(result) => {
                job.received = true;
                result
            }
            Err(TryRecvError::Empty) => {
                tx.wake_after(std::time::Duration::from_millis(80));
                return true;
            }
            Err(TryRecvError::Disconnected) => {
                if let Some(job) = self.figma_import.job.take() {
                    if job.format == Format::Figma && let Some(target) = &job.target
                        && self.editor().is_some_and(|ed| ed.design.id == target.design)
                    {
                        crate::relink::discover(self, job.revisions.clone(), tx);
                    }
                    if !job.received {
                        self.import_error(match job.format {
                            Format::Paper => tr!("The Paper import stopped. Try importing the link again."),
                            Format::Figma => tr!("The Figma import stopped before it could read any layers. Try importing a saved .fig file."),
                            Format::Sketch | Format::Penpot => tr!("The import stopped. Choose the file again."),
                        }.into());
                    } else if job.imported + job.failures > 1 {
                        self.finish_import_batch(job);
                    }
                }
                return true;
            }
        };
        let Some(mut job) = self.figma_import.job.take() else {
            return false;
        };
        self.finish_import_file(&mut job, result.0.as_deref(), result.1, tx);
        self.figma_import.job = Some(job);
        tx.wake_after(std::time::Duration::from_millis(80));
        true
    }

    fn finish_import_file(
        &mut self,
        job: &mut Job,
        name: Option<&str>,
        result: Result<Decoded, String>,
        tx: &mut Tx,
    ) {
        if job.target.is_none() {
            if let Err(error) = &result {
                job.failures += 1;
                job.reports.extend([name.unwrap_or(job.format.name()).to_owned(), error.clone()]);
                self.import_error(error.clone());
                return;
            }
            let previous = self.editor().map(|editor| editor.design.id.clone());
            let design_name = result.as_ref().ok().and_then(Decoded::name)
                .map(str::trim).filter(|name| !name.is_empty()).unwrap_or("Untitled");
            self.create_named(design_name);
            let Some(editor) = self
                .editor()
                .filter(|editor| Some(&editor.design.id) != previous.as_ref())
            else {
                job.failures += 1;
                job.reports.extend([name.unwrap_or(job.format.name()).to_owned(), "Couldn't create a design for the import.".into()]);
                self.import_error("Couldn't create a design for the import.".into());
                return;
            };
            job.created_name = Some(design_name.to_owned());
            job.target = Some(Target::of(editor));
            crate::tabs::reveal_active(self, tx);
        }
        #[cfg(target_arch = "wasm32")]
        {
            let Some(target) = &job.target else { return };
            let editor = match &mut self.screen {
                Screen::Editor(editor) if editor.design.id == target.design => Some(editor.as_mut()),
                _ => self
                    .background
                    .iter_mut()
                    .find(|editor| editor.design.id == target.design)
                    .map(Box::as_mut),
            };
            let result = match (&self.db, editor, result) {
                (Ok(db), Some(editor), Ok(import)) => import.apply(db, target, &job.into, &editor.images, &job.progress),
                (_, _, Err(error)) => Err(error),
                _ => Err("The import's design was closed. Reopen it and import again.".into()),
            };
            self.finish_import_apply(job, result);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.apply_on_worker(job, result);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn apply_on_worker(&mut self, job: &mut Job, result: Result<Decoded, String>) {
        let Some(target) = &job.target else { return };
        let editor = match &mut self.screen {
            Screen::Editor(editor) if editor.design.id == target.design => Some(editor.as_mut()),
            _ => self
                .background
                .iter_mut()
                .find(|editor| editor.design.id == target.design)
                .map(Box::as_mut),
        };
        let setup = match (&self.db, editor) {
            (Ok(db), Some(editor)) => {
                db.file().map(|path| (PathBuf::from(path), editor.images.clone()))
                    .ok_or_else(|| "Imports need a saved library. Open a local library and try again.".to_owned())
            }
            _ => Err("The import's design was closed. Reopen it and import again.".into()),
        };
        let (sender, receiver) = mpsc::sync_channel(1);
        let target = target.clone();
        let into = job.into.clone();
        let progress = job.progress.clone();
        set_progress(&progress, "Preparing layers and components…", 0, 0);
        let launched = match (setup, result) {
            (Ok((path, images)), Ok(import)) => std::thread::Builder::new()
                .name("sheet-import-apply".into())
                // A Paper file can nest frames and component slots to the layer depth limit.
                .stack_size(8 * 1024 * 1024)
                .spawn(move || {
                sheet_render::workers::background_thread();
                let result = Db::open_worker(&path).map_err(|error| error.to_string())
                    .and_then(|db| import.apply(&db, &target, &into, &images, &progress));
                let _ = sender.send(result);
            }).map(|_| ()).map_err(|error| format!("Couldn't start the import worker ({error}).")),
            (Err(error), _) | (_, Err(error)) => Err(error),
        };
        match launched {
            Ok(()) => job.applying = Some(receiver),
            Err(error) => self.finish_import_apply(job, Err(error)),
        }
    }

    fn finish_import_apply(&mut self, job: &mut Job, result: Result<Completed, String>) {
        let name = job.names.get(job.imported + job.failures).map(String::as_str).unwrap_or(job.format.name());
        job.reports.push(name.to_owned());
        let editor = job.target.as_ref().and_then(|target| {
            let editor = match &mut self.screen {
                Screen::Editor(editor) if editor.design.id == target.design => Some(editor.as_mut()),
                _ => self.background.iter_mut().find(|editor| editor.design.id == target.design).map(Box::as_mut),
            };
            editor
        });
        let created_name = job.created_name.take();
        match result {
            Ok(done) => {
                job.revisions.push(done.revision);
                if let (Ok(db), Some(editor)) = (&self.db, editor) {
                    editor.accept_import(db, (done.base.0, &done.base.1), done.revision, done.document, done.display);
                    editor.record_undo(done.inverse);
                    if job.format == Format::Paper {
                        // Show the whole page. Selecting one poster would open the
                        // inspector over its neighbours during the first layout.
                        editor.select(None);
                        editor.pages_expanded = editor.doc.pages().len() > 1;
                        editor.fit();
                    } else {
                        editor.reveal_import_root(&done.root, &job.into);
                    }
                    if done.assets { editor.refresh_assets(db); }
                    editor.status = Some(format!("{} See the import report in Export.", done.report.summary));
                    job.reports.push(done.report.summary.clone());
                    job.reports.extend(done.report.details.iter().cloned());
                    job.advisories.extend(done.report.advisories.iter().cloned());
                    editor.figma_report = Some(done.report);
                } else {
                    job.reports.push("Saved successfully. Reopen the design to see the imported layers.".into());
                }
                job.imported += 1;
            }
            Err(reason) => {
                job.failures += 1;
                job.reports.push(reason.clone());
                if let Some(name) = created_name {
                    if let Some(target) = job.target.take() {
                        self.close_failed_import(&target.design, &name);
                    }
                    self.import_error(reason);
                } else if let Some(editor) = editor {
                    editor.status = Some(reason.clone());
                    editor.figma_report = Some(Report { summary: reason, ..Default::default() });
                }
            }
        }
    }

    fn finish_import_batch(&mut self, job: Job) {
        let summary = tr!("Imported {{0}} {{1}} files. {{2}} failed.", job.imported, job.format.name(), job.failures);
        let editor = job.target.as_ref().and_then(|target| {
            match &mut self.screen {
                Screen::Editor(ed) if ed.design.id == target.design => Some(ed.as_mut()),
                _ => self.background.iter_mut().find(|ed| ed.design.id == target.design).map(Box::as_mut),
            }
        });
        if let Some(ed) = editor {
            ed.status = Some(if job.format == Format::Figma && job.imported > 1 {
                format!("{summary} Use File → Review Component Links to connect libraries.")
            } else {
                format!("{summary} See the import report in Export.")
            });
            ed.figma_report = Some(Report {
                summary, details: job.reports, advisories: job.advisories, file_names: job.names,
                component_links: job.format == Format::Figma,
            });
        } else {
            self.import_error(format!("{summary} {}", job.reports.join(" ")));
        }
    }

}

fn apply_figma(db: &Db, target: &Target, import: &FigmaImport, into: &Destination, images: &sheet_render::Images, progress: &SharedProgress) -> Result<Completed, String> {
    let placement = || match into {
        Destination::Pages => Placement::Pages,
        Destination::Selection { page, origin } => Placement::Selection {
            page: page.as_deref(),
            origin: *origin,
        },
    };
    save_import(db, target, images, progress, Format::Figma, |doc| {
        let mut sources = BTreeMap::new();
        let mut assets = Vec::new();
        let mut details = Vec::new();
        for (name, bytes) in import.images() {
            let Some(media) = sheet_figma::image_media(bytes) else {
                details.push(format!("Image {name}: unsupported image format."));
                continue;
            };
            let asset = ImportAsset::new(format!("Figma {name}"), media, bytes);
            sources.insert(name.to_owned(), format!("/api/asset/{}", asset.id()));
            assets.push(asset);
        }
        let plan = import.plan(doc, placement(), &sources)?;
        let mut tx = Transaction::new("Import from Figma", plan.operations);
        tx.figma = Some(Box::new(plan.sources));
        details.extend(plan.warnings);
        let summary = format!("Imported {} Figma layers. {} use auto layout.", plan.layer_count, plan.flex_count);
        let report = Report { summary, details, advisories: plan.advisories, component_links: true, ..Default::default() };
        Ok(Prepared { tx, roots: plan.roots, report, assets })
    })
}

pub(crate) struct Prepared<'a> {
    pub tx: Transaction,
    pub roots: Vec<NodeId>,
    pub report: Report,
    pub assets: Vec<ImportAsset<'a>>,
}

fn save_import<'a>(
    db: &Db, target: &Target, images: &sheet_render::Images, progress: &SharedProgress,
    format: Format, mut prepare: impl FnMut(&Document) -> Result<Prepared<'a>, String>,
) -> Result<Completed, String> {
    for _ in 0..2 {
        set_progress(progress, "Preparing layers and components…", 0, 0);
        let base = db.current_design(&target.design).map(|(summary, doc)| (summary.revision, doc)).map_err(|error| error.to_string())?;
        let Prepared { tx, roots, mut report, assets } = prepare(&base.1)?;
        let root = roots.first().cloned().ok_or("No layers were selected for import.")?;
        let mut notify = |completed, total| {
            if completed == total { set_progress(progress, "Saving design…", 0, 0); }
            else { set_progress(progress, "Applying layers and components…", completed, total); }
        };
        let result = match format {
            Format::Figma | Format::Sketch | Format::Penpot => db.apply_import_with_progress(&target.design, base.0, &tx, &assets, &mut notify),
            Format::Paper => db.apply_public_import(&target.design, (base.0, &base.1), &tx, &assets, &mut notify),
        };
        match result.map_err(|err| err.to_string())? {
            Applied::Applied {
                revision,
                document,
                inverse,
                ..
            } => {
                set_progress(progress, "Preparing the imported page…", 0, 0);
                report.check_fonts(&document, &roots);
                let display = Editor::prepare_import_display(&document, &root, images);
                return Ok(Completed { base, revision, document, inverse, root, report, assets: !assets.is_empty(), display });
            }
            Applied::Stale { .. } | Applied::Duplicate { .. } => {
                // Re-read and remap against the current revision on the worker.
            }
        }
    }
    Err(
        "The design kept changing during import. Try again after the other edits settle."
            .into(),
    )
}

impl Editor {
    #[cfg(test)]
    fn apply_figma(&mut self, db: &Db, import: &FigmaImport, into: &Destination) -> Result<Report, String> {
        let done = apply_figma(db, &Target::of(self), import, into, &self.images, &Default::default())?;
        self.accept_import(db, (done.base.0, &done.base.1), done.revision, done.document, done.display);
        self.record_undo(done.inverse);
        self.reveal_import_root(&done.root, into);
        if done.assets { self.refresh_assets(db); }
        Ok(done.report)
    }

    fn reveal_import_root(&mut self, root: &str, into: &Destination) {
        let inspector_was_open = self.right_open;
        self.reveal(root);
        if matches!(into, Destination::Pages) {
            if self.doc.is_page_node(root) {
                let first = self
                    .index
                    .children(root)
                    .iter()
                    .find(|id| self.layout.by_node.contains_key(*id))
                    .cloned();
                self.select(first);
            }
            self.fit();
            // A newly visible inspector changes the viewport on the next layout.
            if !inspector_was_open && self.right_open {
                self.fitted = false;
            }
        }
    }
}

fn configured_token() -> Option<String> {
    std::env::var("FIGMA_TOKEN")
        .ok()
        .filter(|token| !token.trim().is_empty())
}

/// Stage-local percentages count actual completed model operations, never elapsed time.
/// Decode, mapping, saving and layout have no reliable total and remain indeterminate.
pub fn progress_dialog(t: &Theme, state: &ImportState) -> Option<El> {
    let job = state.job.as_ref()?;
    let index = job.imported + job.failures;
    let name = job.names.get(index).or_else(|| job.names.last()).map(String::as_str).unwrap_or(job.format.name());
    let progress = if index >= job.names.len() {
        Progress { stage: "Finishing import…", ..Default::default() }
    } else if job.applying.is_some() {
        job.progress.lock().unwrap_or_else(|error| error.into_inner()).clone()
    } else {
        Progress { stage: job.format.reading(), ..Default::default() }
    };
    let fraction = (progress.total > 0).then(|| progress.completed.min(progress.total) as f64 / progress.total as f64);
    let stage = crate::i18n::text(progress.stage);
    let elapsed = job.started.elapsed().as_secs();
    let mut track = rune::el().key("figma/progress").w(360.).h(6.).radius(3.).clip_rounded(3.)
        .fill(t.ink.alpha(0.10)).role("progressbar").label(stage);
    let stage = match fraction {
        Some(share) => {
            track = track.range_value(share * 100., 0., 100.).child(rune::el().key("figma/progress/fill")
                .w(360. * share as f32).h(6.).radius(3.).fill(t.accent_fill));
            format!("{stage} {:.0}%", (share * 100.).floor())
        }
        None => {
            track = track.child(rune::el().key("figma/progress/sweep").absolute(0., 0.).w(110.).h(6.).radius(3.).fill(t.accent_fill)
                .looping(rune::LoopSpec::slide(1.3, [-1., 0.], [3.3, 0.]).essential(true)));
            stage.to_owned()
        }
    };
    let heading = tr!("Importing from {{0}}", job.format.name());
    let panel = col().w(400.).padding(20.).gap(12.)
        .child(import_heading(t, job.format, &heading))
        .child(label(tr!("File {{0}} of {{1}} · {{2}}", (index + 1).min(job.names.len()), job.names.len(), name), ty::SM, t.muted_fg).wrap().w_full())
        .child(label(stage, ty::SM, t.ink).key("figma/progress/stage").wrap().w_full())
        .child(track)
        .child(label(tr!("{{0}}:{{1}} elapsed · Editing resumes when the import finishes.", elapsed / 60, format_args!("{:02}", elapsed % 60)), ty::XS, t.muted_fg).wrap().w_full());
    Some(import_modal(t, "figma/import-progress", panel, |_| {}).role("dialog").label(heading))
}

fn import_heading(t: &Theme, format: Format, title: &str) -> El {
    row().w_full().items_center().gap(9.)
        .child(rune::icon(format.logo(), 20.).color(t.ink).a11y_hidden())
        .child(label(title.to_owned(), ty::TITLE, t.ink).role("heading"))
}

pub fn link_dialog(t: &Theme, dialog: &LinkDialog) -> El {
    let paper = dialog.format == Format::Paper;
    let title = tr!("Import from {{0}}", dialog.format.name());
    let (field, key, placeholder) = if paper {
        (tr!("Public Paper URL"), "paper/url", "https://app.paper.design/file/…")
    } else {
        (tr!("Figma Design URL"), "figma/url", "https://www.figma.com/design/…")
    };
    let url = text_input(&dialog.url, ty::SM)
        .key(key).w_full().color(t.ink).label(field).placeholder(placeholder, t.muted_fg)
        .on_edit(|s: &mut App| match s.figma_import.link_dialog.as_mut() {
            Some(dialog) => &mut dialog.url,
            None => &mut s.scratch,
        })
        .on_submit(App::submit_link);
    let mut content = col().w(440.).padding(22.).gap(16.)
        .child(import_heading(t, dialog.format, &title))
        .child(col().w_full().gap(5.)
            .child(label(field, ty::MEDIUM, t.ink))
            .child(field_input(t, url, key).h(34.)));
    if paper {
        content = content.child(label(tr!("All pages will be imported as editable layers."), ty::SM, t.muted_fg).mt(-8.).wrap().w_full());
    } else {
        let hint = if configured_token().is_some() {
            tr!("Leave blank to use FIGMA_TOKEN.")
        } else {
            tr!("Create a token in Figma’s security settings with file_content:read access.")
        };
        let token = text_input(&dialog.token, ty::SM)
            .key("figma/token").w_full().color(t.ink).label(tr!("Figma personal access token"))
            .on_edit(|s: &mut App| match s.figma_import.link_dialog.as_mut() {
                Some(dialog) => &mut dialog.token,
                None => &mut s.scratch,
            })
            .on_submit(App::submit_link);
        content = content.child(col().w_full().gap(5.)
            .child(label(tr!("Personal access token"), ty::MEDIUM, t.ink))
            .child(field_input(t, token, "figma/token").h(34.))
            .child(label(hint, ty::XS, t.muted_fg).wrap().w_full()));
    }
    if let Some(error) = &dialog.error {
        content = content.child(
            label(crate::i18n::message(error), ty::SM, t.destructive)
                .key("figma/error")
                .wrap()
                .w_full(),
        );
    }
    let cancel = |s: &mut App| s.figma_import.link_dialog = None;
    let actions = row().w_full().pt(4.).gap(8.).items_center()
        .children((!paper).then(|| {
            row().key("figma/choose-file").h(30.).px(8.).ml(-8.).gap(6.).items_center().radius(8.)
                .hover(t.hover).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
                .child(crate::icons::icon("file-import", 15., t.muted_fg))
                .child(label(tr!("Choose .fig file…"), ty::MEDIUM, t.ink))
                .on_press(|s: &mut App, tx: &mut Tx| {
                    s.figma_import.link_dialog = None;
                    s.choose_figma_files(tx);
                })
        }))
        .child(rune::el().grow(1.))
        .child(ghost(t, "figma/cancel", tr!("Cancel")).h(30.).on_press(cancel))
        .child(primary(t, "figma/submit", tr!("Import")).on_press(App::submit_link));
    import_modal(t, "figma/link-dialog", content.child(actions), cancel)
        .role("dialog").label(title).modal(false, cancel)
}

pub fn controls(t: &Theme, report: Option<&Report>) -> El {
    let mut body = col().w_full().gap(6.0);
    if let Some(report) = report {
        if report.component_links {
            body = body.child(secondary(t, "figma/review", tr!("Review component links…")).on_press(crate::relink::open));
        }
        body = body.child(label(tr!("Import"), ty::LABEL, t.muted_fg)).child(label(crate::i18n::message(&report.summary), ty::SM, t.ink).wrap().w_full());
        // Advisories survive image notes and earlier files in a batch. Keep the
        // structured priority instead of inferring severity from warning text.
        for (index, advisory) in report.advisories.iter().enumerate() {
            body = body.child(label(crate::i18n::message(advisory), ty::SM, t.ink).key(format!("figma/report/advisory/{index}")).wrap().w_full());
        }
        let details: Vec<_> = report.details.iter().filter(|detail| !report.advisories.contains(detail)).collect();
        for &detail in details.iter().take(100) {
            let line = if report.file_names.contains(detail) {
                label(detail.clone(), ty::MEDIUM, t.ink)
            } else {
                label(crate::i18n::message(detail), ty::XS, t.muted_fg)
            };
            body = body.child(line.wrap().w_full());
        }
        if details.len() > 100 {
            body = body.child(label(
                tr!("{{0}} more import notes.", details.len() - 100),
                ty::XS,
                t.muted_fg,
            ));
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Runtime;

    #[test]
    fn import_reports_translate_counts_but_not_file_names() {
        use crate::i18n::{Language, message};
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let name = "Imported 4 Figma layers. 1 use auto layout.";
        let summary = "Imported 12 Figma layers. 7 use auto layout.";
        let missing = format!("{summary} 3 missing font families.");
        app.editor_mut().expect("editor").figma_report = Some(Report {
            summary: "Imported 1 Figma files. 0 failed.".into(),
            details: vec![name.into(), missing.clone()],
            file_names: vec![name.into()],
            ..Default::default()
        });
        let mut rt = Runtime::new(app, |s, cx| controls(&s.theme(cx), s.editor().and_then(|e| e.figma_report.as_ref())), (800., 600.), rune::Env::default());
        for language in [Language::Korean, Language::Japanese, Language::Chinese] {
            rt.update(|s, _| s.choose_language(language));
            rt.frame(0.3);
            let shown = message(&missing);
            assert!(["12", "7", "3"].iter().all(|n| shown.contains(n)));
            assert!(!shown.contains("Imported") && !shown.contains("missing font"));
            assert!(!message(summary).contains("use auto layout"));
            assert!(!message(&format!("{summary} 1 missing font family.")).contains("missing font"));
            assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some(name)));
            assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some(&shown)));
        }
    }

    #[test]
    fn figma_text_report_only_names_missing_families_from_this_import() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let source = sheet_figma::from_rest(&serde_json::json!({"nodes":{"1:1":{"document":{
            "id":"1:1", "type":"TEXT", "name":"Headline", "characters":"ABC",
            "size":{"x":240,"y":48}, "style":{"fontFamily":"Inter"},
            "characterStyleOverrides":[0,1,2],
            "styleOverrideTable":{"1":{"fontFamily":"Sheet Missing Test Face"},"2":{"fontFamily":"sheet missing test face"}}
        }}}})).expect("Figma text");
        app.with_editor(|ed, db| {
            ed.drop_text(db, [0., 0.], "Existing text");
            ed.set_style(db, "font-family", Some("Existing Missing Face".into()));
            let report = ed.apply_figma(db, &source, &Destination::Pages).expect("import");
            assert!(report.summary.contains("1 missing font"), "{}", report.summary);
            let details = report.details.join(" ").to_ascii_lowercase();
            assert_eq!(details.matches("sheet missing test face").count(), 1);
            assert!(!details.contains("existing missing face"));
            assert!(details.contains("checkfonts"));
            let available = sheet_figma::from_rest(&serde_json::json!({"nodes":{"2:1":{"document":{
                "id":"2:1", "type":"TEXT", "name":"Body", "characters":"Visible",
                "size":{"x":240,"y":48}, "style":{"fontFamily":"Inter"}
            }}}})).expect("bundled text");
            let report = ed.apply_figma(db, &available, &Destination::Pages).expect("second import");
            assert!(!report.summary.contains("missing font"));
            assert!(report.details.is_empty());
        });
    }

    #[test]
    fn batch_advisories_stay_visible_past_image_notes_and_earlier_files() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let target = Target::of(app.editor().expect("editor"));
        let (_sender, receiver) = mpsc::sync_channel(1);
        let early = "This import brings the design to 30000 nodes. Designs above 25000 nodes may be slower to edit and render.".to_owned();
        let late = "This import brings the design to 60000 nodes. Designs above 25000 nodes may be slower to edit and render.".to_owned();
        let mut reports: Vec<_> = (0..101).map(|index| format!("Image {index}: unsupported image format.")).collect();
        reports.push(early.clone());
        reports.extend((0..101).map(|index| format!("First file note {index}")));
        reports.push(late.clone());
        app.finish_import_batch(Job {
            format: Format::Figma,
            target: Some(target), into: Destination::Pages, receiver, applying: None,
            received: true, imported: 2, revisions: vec![], failures: 0, reports,
            advisories: vec![early.clone(), late.clone()], progress: Default::default(),
            names: vec!["first.fig".into(), "second.fig".into()], started: Instant::now(), created_name: None,
        });
        let report = app.editor().unwrap().figma_report.as_ref().unwrap();
        assert_eq!(report.advisories, vec![early, late]);
        assert!(report.details.len() > 200);
        let mut rt = Runtime::new(app, |s, cx| controls(&s.theme(cx), s.editor().and_then(|editor| editor.figma_report.as_ref())), (1100., 760.), rune::Env::default());
        rt.frame(0.);
        for index in 0..2 {
            assert!(rt.find(&format!("figma/report/advisory/{index}")).is_some(), "both files' advisories must precede the capped notes");
        }
    }

    #[test]
    fn import_progress_stays_responsive_while_the_worker_owns_the_writer() {
        let directory = tempfile::tempdir().expect("test library");
        let path = directory.path().join("sheet.db");
        let mut app = App::init_at(path.clone(), true);
        app.create();
        let target = Target::of(app.editor().expect("editor"));
        let design = target.design.clone();
        let (entered_tx, entered_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            let db = Db::open_worker(&path).expect("worker db");
            let tx = Transaction::new("Worker", vec![sheet_model::Operation::PageSetName { name: Some("Imported".into()) }]);
            db.apply_import_with_progress(&design, 0, &tx, &[], &mut |done, _| {
                if done == 0 {
                    entered_tx.send(()).expect("notify UI test");
                    // Bound the wait so a regression fails instead of hanging the suite.
                    let _ = release_rx.recv_timeout(std::time::Duration::from_secs(3));
                }
            }).expect("worker commits");
        });
        entered_rx.recv_timeout(std::time::Duration::from_secs(5)).expect("worker owns writer");
        let (_decode_tx, receiver) = mpsc::sync_channel(1);
        let (_done_tx, applying) = mpsc::sync_channel(1);
        let progress = SharedProgress::default();
        set_progress(&progress, "Applying layers and components…", 25, 100);
        app.figma_import.job = Some(Job {
            format: Format::Figma,
            target: Some(target), into: Destination::Pages, receiver, applying: Some(applying),
            received: true, imported: 0, revisions: Vec::new(), failures: 0, reports: Vec::new(), advisories: Vec::new(),
            progress: progress.clone(), names: vec!["test.fig".into()], started: Instant::now(), created_name: None,
        });
        let mut rt = Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
        let started = Instant::now();
        rt.update(|app, tx| { assert!(crate::poll(app, 0., tx)); });
        rt.frame(0.);
        assert!(started.elapsed() < std::time::Duration::from_millis(500), "UI must not wait for the import writer");
        let value = |rt: &Runtime<App>| rt.accessibility_tree().nodes.into_iter()
            .find(|(_, node)| node.author_id() == Some("figma/progress"))
            .expect("visible accessible progress bar").1.numeric_value();
        assert_eq!(value(&rt), Some(25.));
        set_progress(&progress, "Saving design…", 0, 0);
        rt.frame(0.1);
        assert_eq!(value(&rt), None, "unknown totals must not pretend to be a percentage");
        let count = rt.state.db.as_ref().expect("db").list(sheet_db::Listing::Active).expect("read during import").len();
        rt.state.create();
        assert_eq!(rt.state.db.as_ref().unwrap().list(sheet_db::Listing::Active).unwrap().len(), count, "native menu writes are deferred during import");
        release_tx.send(()).expect("release worker");
        worker.join().expect("worker completed");
    }

    #[test]
    fn paper_link_dialog_has_no_token_and_keeps_bad_links_editable() {
        let app = App::init_at(":memory:".into(), true);
        let mut rt = Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
        rt.update(|app, tx| assert!(crate::shortcuts::Command::PaperLink.run(app, tx)));
        rt.frame(0.);
        assert!(rt.find("paper/url").is_some());
        assert!(rt.find("figma/token").is_none());
        rt.update(|app, tx| {
            let bad = "https://example.com/file/01K09J6V2R7YADZ1M0W6JBRJ0A";
            app.figma_import.link_dialog.as_mut().unwrap().url = TextEdit::new(bad);
            app.submit_link(tx);
            let dialog = app.figma_import.link_dialog.as_ref().unwrap();
            assert!(dialog.error.is_some());
            assert_eq!(dialog.url.text, bad);
            assert!(!app.figma_import.is_importing());
            assert!(app.db.as_ref().unwrap().list(sheet_db::Listing::Active).unwrap().is_empty());
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn finish_design_import(rt: &mut Runtime<App>, timeout: u64) -> f64 {
        let deadline = Instant::now() + std::time::Duration::from_secs(timeout);
        let mut time = 0.;
        while rt.state.figma_import.is_importing() && Instant::now() < deadline {
            rt.update(|app, tx| { app.poll_figma_import(tx); });
            rt.frame(time);
            time += 0.1;
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!rt.state.figma_import.is_importing());
        assert!(rt.state.figma_import.review.is_none());
        time
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "requires SHEET_TEST_PAPER_URL pointing to a nonempty public Paper file"]
    fn live_paper_link_opens_and_saves_editable_layers() {
        let url = std::env::var("SHEET_TEST_PAPER_URL").expect("public Paper URL");
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sheet.db");
        let app = App::init_at(path.clone(), true);
        let mut rt = Runtime::new(app, crate::view, (1200., 800.), rune::Env::default());
        rt.frame(0.);
        rt.click("home/import");
        rt.frame(0.016);
        rt.click("menu/item/1/paper");
        rt.frame(0.032);
        rt.update(|app, tx| {
            app.figma_import.link_dialog.as_mut().unwrap().url = TextEdit::new(url);
            app.submit_link(tx);
            assert!(app.figma_import.is_importing());
        });
        finish_design_import(&mut rt, 120);
        let ed = match &rt.state.screen {
            Screen::Home(home) => panic!("Paper import failed: {:?}", home.error),
            Screen::Editor(ed) => ed,
        };
        let report = ed.figma_report.as_ref().unwrap();
        eprintln!("{} {:?}", report.summary, report.details);
        let saved = Db::open(&path).unwrap().get(&ed.design.id).unwrap();
        assert_eq!(saved.summary.revision, 1);
        assert_eq!(saved.document.nodes, ed.doc.nodes);
        assert!(!saved.document.nodes.is_empty());
        rt.state.with_editor(|ed, db| {
            ed.undo(db);
            assert!(ed.doc.nodes.is_empty());
            ed.redo(db);
            assert_eq!(ed.doc.nodes, saved.document.nodes);
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn public_paper_snapshot_opens_from_home_and_can_be_undone_and_redone() {
        use sheet_paper::file::{file_link, from_snapshot};

        let directory = tempfile::tempdir().unwrap();
        let app = App::init_at(directory.path().join("sheet.db"), true);
        let mut rt = Runtime::new(app, crate::view, (1200., 800.), rune::Env::default());
        let link = file_link("https://app.paper.design/file/01K09J6V2R7YADZ1M0W6JBRJ0A/Pa2").unwrap();
        let data = serde_json::json!({
            "resource":{"name":"Two posters"},"accessLevel":1,
            "file":{"id":"01K09J6V2R7YADZ1M0W6JBRJ0A","pages":[{"id":"Pa1","label":"A"},{"id":"Pa2","label":"B"}],
                "nodes":{"root_node_Pa1":{},"root_node_Pa2":{},
                    "a":{"label":"First","component":"Text","styles":{"fontFamily":"t:1","width":900},"b":{"0":["O",["Hello"]]}},
                    "b":{"label":"Second","component":"Frame","styles":{"left":"1024px","width":900,"height":120}},
                    "c":{"label":"Third","component":"Frame","styles":{"width":240,"height":120}}},
                "nodeRelationships":{"a":"root_node_Pa1:O","b":"root_node_Pa1:f","c":"root_node_Pa2:O"},
                "theme":{"tokens":{"t:1":{"type":"fontFamily","name":"display","value":"Inter"}}}
            }
        });
        let file = from_snapshot(&link, &data.to_string()).unwrap();
        let (sender, receiver) = mpsc::channel();
        rt.state.figma_import.job = Some(Job {
            format: Format::Paper, applying: None, progress: Default::default(), names: vec!["Paper link".into()],
            started: Instant::now(), created_name: None, target: None, into: Destination::Pages,
            receiver, received: false, imported: 0, revisions: vec![], failures: 0, reports: vec![], advisories: vec![],
        });
        sender.send((None, Ok(Decoded::Paper(file)))).unwrap();
        drop(sender);
        let time = finish_design_import(&mut rt, 10);
        assert!(rt.state.editor().is_some());
        rt.state.with_editor(|ed, db| {
            assert_eq!(ed.design.name, "Two posters");
            assert_eq!(ed.doc.pages().len(), 2);
            assert!(ed.pages_expanded && ed.selected.is_none());
            assert_eq!(ed.fit_camera(), Some((ed.pan, ed.zoom)));
            let report = ed.figma_report.as_ref().unwrap();
            assert!(report.summary.contains("Paper") && !report.summary.contains("missing font"), "{}", report.summary);
            let saved = db.get(&ed.design.id).unwrap();
            assert_eq!(saved.summary.revision, 1);
            assert_eq!(saved.document.nodes, ed.doc.nodes);
        });
        let page = rt.state.editor().unwrap().doc.pages()[1].id.clone().unwrap();
        rt.frame(time);
        crate::workflow_tests::show_layers(&mut rt);
        rt.click(&format!("page/{page}"));
        rt.frame(time + 0.1);
        rt.state.with_editor(|ed, db| {
            assert_eq!(ed.page.as_deref(), Some(page.as_str()));
            assert_eq!(ed.fit_camera(), Some((ed.pan, ed.zoom)));
            let saved = db.get(&ed.design.id).unwrap();
            ed.undo(db);
            assert!(ed.doc.nodes.is_empty() && ed.doc.variables().is_empty());
            ed.redo(db);
            assert_eq!(ed.doc.nodes, saved.document.nodes);
            assert_eq!(ed.doc.variables(), saved.document.variables());
        });
    }

    #[test]
    fn figma_link_dialog_masks_tokens_and_rejects_invalid_links_before_import() {
        let app = App::init_at(":memory:".into(), true);
        let mut rt = Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
        rt.update(|app, tx| {
            app.show_figma_link_dialog(tx);
            let dialog = app.figma_import.link_dialog.as_mut().expect("link dialog");
            assert!(dialog.token.is_secure());
            dialog.url = TextEdit::new("https://example.com/design/file");
            app.submit_link(tx);
            let dialog = app.figma_import.link_dialog.as_ref().expect("invalid link stays editable");
            assert!(dialog.error.is_some());
            assert!(app.figma_import.job.is_none());
        });
    }

    #[test]
    fn figma_import_from_home_opens_a_design_after_the_first_success() {
        let directory = tempfile::tempdir().expect("test library");
        let app = App::init_at(directory.path().join("sheet.db"), true);
        let mut rt = Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
        let (sender, receiver) = mpsc::sync_channel(1);
        rt.state.figma_import.job = Some(Job {
            format: Format::Figma,
            applying: None,
            progress: Default::default(),
            names: vec!["broken.fig".into(), "good.fig".into()],
            started: Instant::now(),
            created_name: None,
            target: None,
            into: Destination::Pages,
            receiver,
            received: false,
            imported: 0,
            revisions: Vec::new(),
            failures: 0,
            reports: Vec::new(),
            advisories: Vec::new(),
        });
        sender
            .send((Some("broken.fig".into()), Err("Couldn't read the Figma file.".into())))
            .unwrap();
        rt.update(|app, tx| assert!(app.poll_figma_import(tx)));
        assert!(rt.state.editor().is_none());
        assert!(
            rt.state
                .db
                .as_ref()
                .unwrap()
                .list(sheet_db::Listing::Active)
                .unwrap()
                .is_empty()
        );

        let imported = sheet_figma::from_rest(&serde_json::json!({"nodes":{"1:1":{"document":{
            "id":"1:1", "type":"FRAME", "name":"Imported card",
            "size":{"x":320,"y":240}, "children":[]
        }}}}))
        .expect("Figma layer response");
        sender.send((Some("good.fig".into()), Ok(Decoded::figma(imported)))).unwrap();
        drop(sender);
        rt.update(|app, tx| assert!(app.poll_figma_import(tx)));
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while rt.state.figma_import.is_importing() && Instant::now() < deadline {
            rt.update(|app, tx| { app.poll_figma_import(tx); });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!rt.state.figma_import.is_importing(), "worker finishes without blocking poll");
        let editor = rt.state.editor().expect("import opens a new design");
        let report = editor.figma_report.as_ref().expect("combined report");
        assert!(report.details.iter().any(|outcome| outcome.starts_with("broken.fig")));
        assert!(report.details.iter().any(|outcome| outcome.starts_with("good.fig")));
        assert!(
            editor
                .doc
                .nodes
                .keys()
                .any(|id| editor.doc.layer_name(id) == "Imported card")
        );
        assert_eq!(
            rt.state
                .db
                .as_ref()
                .unwrap()
                .list(sheet_db::Listing::Active)
                .unwrap()
                .len(),
            1
        );
        assert!(rt.state.figma_import.job.is_none());
    }

    #[test]
    fn automatic_discovery_after_batch_and_individual_imports() {
        for batches in [vec![vec![0, 1]], vec![vec![0], vec![1]], vec![vec![1], vec![0]]] {
            let directory = tempfile::tempdir().unwrap();
            let mut app = App::init_at(directory.path().join("sheet.db"), true);
            app.create();
            let mut rt = Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
            let mut time = 0.;
            for batch in batches {
                let (sender, receiver) = mpsc::channel();
                let target = Target::of(rt.state.editor().unwrap());
                rt.state.figma_import.job = Some(Job {
                    format: Format::Figma,
                    applying: None, progress: Default::default(), names: vec![],
                    started: Instant::now(), created_name: None, target: Some(target),
                    into: Destination::Pages, receiver, received: false, imported: 0,
                    revisions: vec![], failures: 0, reports: vec![], advisories: vec![],
                });
                for index in batch {
                    let source = sheet_figma::from_rest(&serde_json::json!({
                        "name": if index == 0 { "Library" } else { "Kit" },
                        "document":{"id":format!("{}:1", index + 1),"type":"COMPONENT","name":"Badge","size":{"x":20,"y":20}}
                    })).unwrap();
                    sender.send((None, Ok(Decoded::figma(source)))).unwrap();
                }
                drop(sender);
                let start = Instant::now();
                loop {
                    time += 0.1;
                    rt.update(|app, tx| { app.poll_figma_import(tx); crate::relink::poll(app, tx); });
                    rt.frame(time);
                    if rt.state.figma_import.job.is_none() && rt.state.figma_import.review.as_ref().is_none_or(|d| d.visible()) { break; }
                    assert!(start.elapsed().as_secs() < 10);
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                let ed = rt.state.editor().unwrap();
                if ed.revision() == 1 {
                    assert!(rt.state.figma_import.review.is_none(), "no matches must stay quiet");
                } else {
                    assert!(rt.find("relink/offer/0").is_some());
                    assert_eq!(ed.revision(), 2, "discovery must not apply changes");
                }
            }
            rt.state.create();
            rt.update(|app, tx| { crate::relink::poll(app, tx); });
            assert!(rt.state.figma_import.review.is_none(), "switching designs cancels discovery");
        }
    }

    #[test]
    fn review_links_in_the_editor_and_undo() { exercise_links(false); }

    #[test]
    fn automatic_links_require_consent_and_support_decline() { exercise_links(true); }

    fn exercise_links(automatic: bool) {
        let directory = tempfile::tempdir().unwrap();
        let mut app = App::init_at(directory.path().join("sheet.db"), true);
        app.create();
        for (id, name) in [("7:1", "Library"), ("42:1", "Kit")] {
            let source = sheet_figma::from_rest(&serde_json::json!({
                "name":name, "document":{"id":id,"type":"COMPONENT","name":"Badge","size":{"x":20,"y":20}}
            })).unwrap();
            app.with_editor(|ed, db| { ed.apply_figma(db, &source, &Destination::Pages).unwrap(); });
        }
        let before = app.editor().unwrap().doc.clone();
        let mut rt = Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
        if automatic {
            rt.update(|app, tx| crate::relink::discover(app, vec![2], tx));
        } else { rt.update(crate::relink::open); }
        let mut time = 0.;
        let keys = if automatic { vec!["relink/close"] } else { vec!["relink/import/0", "relink/import/1", "relink/group/0", "relink/group/0", "relink/apply"] };
        for key in keys {
            let start = rune::time::Instant::now();
            loop {
                time += 0.1;
                rt.update(|app, tx| { crate::relink::poll(app, tx); });
                rt.frame(time);
                if let Some((x,y)) = rt.find(key) {
                    rt.pointer_down(x,y);
                    rt.frame(time + 0.02);
                    rt.pointer_up(x,y);
                    rt.frame(time + 0.04);
                    break;
                }
                assert!(start.elapsed().as_secs()<5, "missing {key}");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        if automatic {
            assert_eq!(rt.state.editor().unwrap().revision(), 2);
            assert_eq!(rt.state.editor().unwrap().doc.instances, before.instances);
            assert!(rt.state.figma_import.review.is_none());
            rt.update(|app, tx| crate::relink::discover(app, vec![1, 2], tx));
            for key in ["relink/offer/0", "relink/apply"] {
                let start = Instant::now();
                loop {
                    time += 0.1;
                    rt.update(|app, tx| { crate::relink::poll(app, tx); });
                    rt.frame(time);
                    if let Some((x,y)) = rt.find(key) {
                        assert_eq!(rt.state.editor().unwrap().revision(), 2);
                        rt.pointer_down(x,y); rt.frame(time + 0.02);
                        rt.pointer_up(x,y); rt.frame(time + 0.04); break;
                    }
                    assert!(start.elapsed().as_secs() < 5, "missing {key}");
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
        }
        for _ in 0..500 {
            rt.update(|app, tx| { crate::relink::poll(app, tx); });
            if rt.state.editor().unwrap().revision() == 3 { break; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let ed = rt.state.editor().unwrap();
        assert_eq!(ed.revision(), 3);
        assert_eq!(ed.doc.nodes, before.nodes);
        let linked = ed.doc.instances.clone();
        assert_ne!(linked, before.instances);
        rt.state.with_editor(|ed, db| {
            ed.undo(db);
            assert_eq!(ed.doc.instances, before.instances);
            ed.redo(db);
            assert_eq!(ed.doc.instances, linked);
        });
    }

    #[test]
    #[ignore = "requires two related Figma exports and capacity for the combined design"]
    fn imported_library_links_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = App::init_at(directory.path().join("sheet.db"), true);
        app.create();
        for key in ["SHEET_TEST_LIBRARY", "SHEET_TEST_KIT"] {
            let path = PathBuf::from(std::env::var_os(key).expect("fixture path"));
            let source = sheet_figma::from_path(&path).unwrap();
            app.with_editor(|editor, db| {
                editor.apply_figma(db, &source, &Destination::Pages).unwrap();
                eprintln!("{key}: {} nodes, {} definitions, {} instances", editor.doc.nodes.len(), editor.doc.components.len(), editor.doc.instances.len());
            });
        }
        app.with_editor(|editor, db| {
            let id = &editor.design.id;
            let batches = db.figma_imports(id, editor.revision()).unwrap();
            assert_eq!(batches.len(), 2);
            let before = &editor.doc;
            for revisions in [vec![batches[0].revision, batches[1].revision], vec![batches[1].revision], vec![batches[0].revision]] {
                let offers = sheet_db::figma::discover(before, &batches, &revisions);
                assert!(offers.iter().any(|(lib, kit, report)| *lib == 0 && *kit == 1 && !report.groups.is_empty()));
                eprintln!("Automatic discovery {:?}: {} directions", revisions, offers.len());
            }
            assert!(sheet_db::figma::discover(before, &batches, &[]).is_empty());
            let report = batches[1].review(before, &batches[0], |i, n| {
                if i % 1024 == 0 { eprintln!("Reviewed {i}/{n}"); }
            });
            eprintln!("{} references, {} groups, skipped {:?}", report.total, report.groups.len(), report.skipped);
            let ops: Vec<_> = report.groups.into_values().flatten().collect();
            eprintln!("{} links", ops.len());
            assert!(!ops.is_empty());
            let tx = Transaction::new("Relink components", ops);
            let Applied::Applied { document, inverse, .. } = db.apply(id, editor.revision(), &tx, "editor").unwrap() else { panic!("stale") };
            eprintln!("{} instance records after relink", document.instances.len());
            assert_eq!(document.nodes, before.nodes);
            assert_eq!(document.components, before.components);
            assert_eq!(sheet_model::Document::parse(document.to_json()).unwrap(), *document);
            let undo = document.apply(&inverse).unwrap();
            assert_eq!(undo.document.instances, before.instances);
            assert_eq!(undo.document.nodes, before.nodes);
            assert_eq!(undo.document.apply(&undo.inverse).unwrap().document, *document);
        });
    }

    #[test]
    fn undo_after_an_import_keeps_agent_edits_made_while_it_was_reading() {
        use sheet_model::{Node, Operation, TextNode, ops::NodePatch};

        let retype = |id: &str, text: &str| Transaction::new("Edit text", vec![Operation::NodePatch {
            id: id.into(), patch: NodePatch::Text { text: text.into() },
        }]);
        let directory = tempfile::tempdir().expect("test library");
        let path = directory.path().join("sheet.db");
        let mut app = App::init_at(path.clone(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_frame(db, 320., 200., "Poster");
            let parent_id = ed.selected.clone();
            let text = |id: &str, text: &str| Operation::NodeInsert {
                node: Node::Text(TextNode { id: id.into(), parent_id: parent_id.clone(), order: 1.0, text: text.into() }),
            };
            ed.transact(db, Transaction::new("Copy", vec![text("title", "Spring"), text("note", "Draft")]));
            ed.transact(db, retype("title", "Autumn"));
            ed.transact(db, retype("note", "Final"));
        });
        let target = Target::of(app.editor().expect("editor"));
        let revision = app.editor().expect("editor").revision();
        let (sender, receiver) = mpsc::sync_channel(1);
        app.figma_import.job = Some(Job {
            format: Format::Figma,
            applying: None, progress: Default::default(), names: vec!["card.fig".into()], started: Instant::now(),
            created_name: None, target: Some(target.clone()), into: Destination::Pages, receiver, received: false,
            imported: 0, revisions: Vec::new(), failures: 0, reports: Vec::new(), advisories: Vec::new(),
        });

        let agent = Db::open_worker(&path).expect("agent");
        let edit = retype("title", "Winter");
        assert!(matches!(agent.apply(&target.design, revision, &edit, "agent"), Ok(Applied::Applied { .. })));
        crate::poll(&mut app, 0.1, &mut Tx::default());
        assert_eq!(app.editor().expect("editor").revision(), revision, "agent edits are not read during an import");

        let imported = sheet_figma::from_rest(&serde_json::json!({"nodes":{"1:1":{"document":{
            "id":"1:1", "type":"FRAME", "name":"Imported card", "size":{"x":320,"y":240}, "children":[]
        }}}})).expect("Figma layer response");
        sender.send((Some("card.fig".into()), Ok(Decoded::figma(imported)))).expect("decoded");
        drop(sender);
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while app.figma_import.is_importing() && Instant::now() < deadline {
            crate::poll(&mut app, 0.2, &mut Tx::default());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!app.figma_import.is_importing(), "the import finishes");

        let read = |db: &Db, id: &str| {
            let doc = db.current_design(&target.design).expect("design").1;
            let imported = doc.nodes.keys().any(|id| doc.layer_name(id) == "Imported card");
            match doc.nodes.get(id) {
                Some(Node::Text(node)) => (node.text.clone(), imported),
                _ => panic!("missing {id}"),
            }
        };
        app.with_editor(|ed, db| {
            assert_eq!(read(db, "title"), ("Winter".into(), true));
            ed.undo(db);
            assert_eq!(read(db, "note"), ("Final".into(), false), "the first Undo removes only the import");
            assert_eq!(read(db, "title"), ("Winter".into(), false));
            ed.undo(db);
            assert_eq!(read(db, "title"), ("Autumn".into(), false), "then the agent's edit, which came before it");
            ed.undo(db);
            assert_eq!(read(db, "note"), ("Draft".into(), false));
            ed.undo(db);
            assert_eq!(read(db, "title"), ("Spring".into(), false), "the older edit to the same text still undoes");
        });
    }

    #[test]
    #[ignore = "requires a published Figma .fig with at least 50 auto-layout frames and embedded images"]
    fn figma_reference_import_saves_large_file_and_images_under_ten_seconds() {
        use rune::time::Instant;

        let fixture = std::env::var_os("SHEET_TEST_FIGMA_LARGE_FILE")
            .expect("path to Figma's Auto Layout Playground .fig");
        let fixture = PathBuf::from(fixture);
        let directory = std::env::temp_dir().join(sheet_model::new_id("sheet-figma-bench"));
        let mut app = App::init_at(directory.join("sheet.sqlite"), true);
        app.create();

        let start = Instant::now();
        let source = sheet_figma::from_path(&fixture).expect("read the Figma-authored file");
        let read_ms = start.elapsed().as_secs_f64() * 1000.0;
        let embedded = source.images().count();
        let mut report = None;
        app.with_editor(|editor, db| {
            report = Some(
                editor
                    .apply_figma(db, &source, &Destination::Pages)
                    .expect("commit imported layout and assets"),
            );
        });
        let elapsed = start.elapsed();

        let editor = app.editor().expect("imported design");
        let flex = editor
            .doc
            .nodes
            .values()
            .filter_map(|node| node.as_element())
            .filter(|node| {
                node.styles
                    .get("display")
                    .is_some_and(|value| value == "flex")
            })
            .count();
        let image_layers = editor
            .doc
            .nodes
            .values()
            .filter_map(|node| node.as_element())
            .filter(|node| {
                node.styles
                    .get("background-image")
                    .is_some_and(|value| value.contains("/api/asset/"))
            })
            .count();
        let db = app.db.as_ref().unwrap();
        let assets = db.assets(sheet_db::AssetScope::Design(&editor.design.id)).expect("list imported images");
        let persisted = db.get(&editor.design.id).expect("read imported document");
        let references = sheet_model::assets::references(&persisted.document);
        assert!(!references.is_empty(), "the fixture should contain imported asset references");
        assert!(references.iter().all(|id| assets.iter().any(|asset| asset.0 == *id)));
        let bytes = assets.iter().map(|asset| asset.3).sum::<i64>();
        let persisted = db.get(&editor.design.id).expect("saved design");
        assert_eq!(persisted.document.nodes.len(), editor.doc.nodes.len());
        assert_eq!(persisted.summary.revision, 1);
        eprintln!(
            "{:.1} ms total ({read_ms:.1} ms decode). {}. {} persisted nodes, {flex} flex elements, {image_layers} layers with images, {} of {embedded} assets saved ({bytes} bytes)",
            elapsed.as_secs_f64() * 1000.0,
            report.unwrap().summary,
            persisted.document.nodes.len(),
            assets.len()
        );
        assert!(
            flex >= 50,
            "use a fixture with at least 50 real auto-layout frames"
        );
        assert!(
            !assets.is_empty() && image_layers > 0,
            "use a fixture with embedded image fills"
        );
        assert!(
            elapsed.as_secs_f64() < 10.0,
            "the import exceeded 10 seconds"
        );
        drop(app);
        std::fs::remove_dir_all(&directory).expect("remove benchmark data folder");
    }

    #[test]
    #[ignore = "requires the Figma Auto Layout Playground .fig and its saved REST document"]
    fn figma_reference_auto_layout_matches_the_rest_geometry() {
        use sheet_model::Document;
        use sheet_render::{Images, lay_out};

        let binary = std::env::var_os("SHEET_TEST_FIGMA_LARGE_FILE")
            .expect("path to Auto Layout Playground .fig");
        let rest = std::env::var_os("SHEET_TEST_FIGMA_REST_FILE")
            .expect("path to Auto Layout Playground document.json");
        let json: serde_json::Value =
            serde_json::from_reader(std::fs::File::open(rest).unwrap()).unwrap();
        let reference_page = &json["document"]["children"][0];
        let reference_child = |parent: &serde_json::Value, name: &str| {
            parent["children"]
                .as_array()
                .unwrap()
                .iter()
                .find(|node| node["name"] == name)
                .unwrap()
                .clone()
        };
        let document = Document::empty("geometry", "Auto layout geometry", 1.0);
        let import = sheet_figma::from_path(&PathBuf::from(binary)).expect("Figma binary");
        let plan = import
            .plan(&document, Placement::Pages, &BTreeMap::new())
            .expect("plan design");
        let document = document
            .apply(&Transaction::new("Import reference", plan.operations))
            .expect("apply design")
            .document;
        let page = document
            .pages()
            .into_iter()
            .find(|page| reference_page["name"] == page.name)
            .expect("imported first page");
        let child = |parent: Option<&str>, name: &str| {
            document
                .ordered_children(parent)
                .into_iter()
                .find(|node| document.layer_name(node.id()) == name)
                .unwrap_or_else(|| panic!("missing {name}"))
                .id()
                .to_owned()
        };
        let (_, layout) = lay_out(&document, &page.id, &Images::default());
        let rect = |id: &str| layout.boxes[layout.by_node[id]].rect;
        let xywh = |bounds: &serde_json::Value| {
            ["x", "y", "width", "height"].map(|key| bounds[key].as_f64().unwrap() as f32)
        };
        let count = document.components.len();
        let instances = document.instances.len();
        assert!(
            count > 0 && instances > 0,
            "the authentic component library stays editable"
        );
        for (section, frame) in [
            ("Reorder the stack", "card deck"),
            ("Apply negative spacing", "card set"),
        ] {
            let nested = reference_child(&reference_child(reference_page, section), frame);
            let id = child(Some(&child(page.id.as_deref(), section)), frame);
            assert_eq!(document.element(&id).unwrap().styles["display"], "flex");
            let [left, top, width, height] = rect(&id);
            let [ref_left, ref_top, ref_width, ref_height] = xywh(&nested["absoluteBoundingBox"]);
            let width_error = (width - ref_width).abs();
            let mut worst_child = 0.0_f32;
            let children = document.ordered_children(Some(&id));
            let expected = nested["children"].as_array().unwrap();
            assert_eq!(children.len(), expected.len());
            for (node, reference) in children.iter().zip(expected) {
                let [x, y, w, _] = rect(node.id());
                let [rx, ry, rw, _] = xywh(&reference["absoluteBoundingBox"]);
                worst_child = worst_child
                    .max((x - left - (rx - ref_left)).abs())
                    .max((y - top - (ry - ref_top)).abs())
                    .max((w - rw).abs());
            }
            eprintln!(
                "{frame}: Figma {ref_width}×{ref_height}, Sheet {width}×{height}, max child x/y/width error {worst_child:.2}px"
            );
            assert!(
                width_error <= 1.0 && worst_child <= 1.0,
                "{frame} diverged from the source auto-layout geometry"
            );
        }
        eprintln!("Reused {count} component definitions across {instances} instances.");
    }

    #[test]
    #[ignore = "requires the Figma-authored fixture, thumbnail, and a GPU; see the native README"]
    fn figma_frame_matches_its_saved_thumbnail() {
        use sheet_model::Document;
        use sheet_render::{CaptureOptions, ImageFormat, Images, capture};

        let path = std::env::var_os("SHEET_TEST_FIGMA_FILE").expect("path to frame.fig");
        let thumbnail =
            std::env::var_os("SHEET_TEST_FIGMA_THUMBNAIL").expect("path to thumbnail.png");
        let thumbnail = image::open(thumbnail)
            .expect("Figma thumbnail")
            .into_rgba8();
        let mut expected = image::RgbaImage::from_pixel(
            thumbnail.width(),
            thumbnail.height(),
            image::Rgba([255; 4]),
        );
        image::imageops::overlay(&mut expected, &thumbnail, 0, 0);
        let source =
            sheet_figma::from_path(&PathBuf::from(path)).expect("read the saved Figma file");
        let document = Document::empty("test", "Figma reference frame", 1.0);
        let plan = source
            .plan(&document, Placement::Pages, &BTreeMap::new())
            .expect("map Figma layers");
        let document = document
            .apply(&Transaction::new("Import reference frame", plan.operations))
            .expect("apply the Figma transaction")
            .document;
        let page = document
            .pages()
            .into_iter()
            .find(|page| page.name == "page-with-frame")
            .expect("the reference page");
        let frame = document
            .ordered_children(page.id.as_deref())
            .into_iter()
            .find(|node| document.layer_name(node.id()) == "frame")
            .expect("the reference frame")
            .id()
            .to_owned();
        let captured = capture(
            std::sync::Arc::new(document),
            &CaptureOptions {
                root: Some(&frame),
                width: 320.0,
                pixel_ratio: 1.25,
                format: ImageFormat::Png,
                images: &Images::default(),
            },
        )
        .expect("render the Figma layers");
        let actual = image::load_from_memory(&captured.bytes)
            .expect("Sheet capture")
            .into_rgba8();
        assert_eq!(actual.dimensions(), expected.dimensions());
        let changed = actual
            .pixels()
            .zip(expected.pixels())
            .filter(|(a, b)| a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 8))
            .count();
        let pixels = (actual.width() * actual.height()) as usize;
        eprintln!("{changed} of {pixels} pixels differ by more than 8 channel levels");
        assert!(changed * 100 <= pixels, "more than 1% of pixels diverged");
    }
}
