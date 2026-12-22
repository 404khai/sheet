//! Editor entry points for Figma imports. Decode on a worker and apply the plan on the
//! editor thread through the same revisioned transaction path as every canvas edit.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use rune::{El, TextEdit, Tx, col, row, text_input};
use sheet_db::{Applied, Db, ImportAsset};
use sheet_figma::{FigmaImport, FileLink, Placement};
use sheet_model::{NodeId, Transaction};

use crate::editor::Editor;
use crate::theme::{Theme, ty};
use crate::widgets::{field_input, label, modal, primary, secondary};
use crate::{App, Screen};

enum Destination {
    Pages,
    Selection {
        page: Option<NodeId>,
        origin: [f32; 2],
    },
}

enum Source {
    Clipboard(String),
    Files(Vec<PathBuf>),
    Link(FileLink, String),
}

pub struct Report {
    pub summary: String,
    pub details: Vec<String>,
}

#[derive(Default)]
pub struct ImportState {
    job: Option<Job>,
    pub link_dialog: Option<LinkDialog>,
    pub review: Option<crate::relink::Dialog>,
}

pub struct LinkDialog {
    url: TextEdit,
    token: TextEdit,
    error: Option<String>,
}

#[derive(Clone)]
struct Target {
    design: String,
    branch: Option<String>,
}

impl Target {
    fn of(editor: &Editor) -> Self {
        Self {
            design: editor.design.id.clone(),
            branch: editor.branch.as_ref().map(|branch| branch.id.clone()),
        }
    }
}

impl ImportState {
    pub fn importing_from_home(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.target.is_none())
    }
}

struct Job {
    target: Option<Target>,
    into: Destination,
    receiver: Receiver<(Option<String>, Result<FigmaImport, String>)>,
    received: bool,
    imported: usize,
    failures: usize,
    reports: Vec<String>,
}

impl App {
    pub fn choose_figma_files(&mut self, tx: &mut Tx) {
        if self.figma_import.job.is_some() {
            self.figma_error("A Figma import is already running.".into());
            return;
        }
        let options = rune::FileDialogOptions {
            title: "Import Figma Design files".into(),
            ..Default::default()
        }
        .filter("Figma Design", &["fig"]);
        let target = self.editor().map(Target::of);
        tx.open_files(options, move |s: &mut App, result, _| match result {
            Ok(Some(paths)) if !paths.is_empty() => {
                s.start_figma_import_at(Source::Files(paths), Destination::Pages, target)
            }
            Ok(Some(_)) => {}
            Ok(None) => {}
            Err(err) => s.figma_error(format!("Couldn't open the file dialog ({err}).")),
        });
    }

    pub fn open_figma_files(&mut self, paths: Vec<PathBuf>) {
        if !paths.is_empty() {
            self.start_figma_import(Source::Files(paths), Destination::Pages);
        }
    }

    pub fn paste_figma(&mut self, html: String) {
        let Some(editor) = self.editor() else { return };
        let origin = editor.to_page([editor.viewport[2] * 0.35, editor.viewport[3] * 0.35]);
        self.start_figma_import(
            Source::Clipboard(html),
            Destination::Selection {
                page: editor.page.clone(),
                origin,
            },
        );
    }

    pub fn show_figma_link_dialog(&mut self, tx: &mut Tx) {
        if self.figma_import.job.is_some() {
            self.figma_error("A Figma import is already running.".into());
            return;
        }
        if self.figma_import.link_dialog.is_none() {
            let mut token = TextEdit::new("");
            token.set_secure(true);
            self.figma_import.link_dialog = Some(LinkDialog {
                url: TextEdit::new(""),
                token,
                error: None,
            });
        }
        tx.focus("figma/url", true);
    }

    fn submit_figma_link(&mut self, tx: &mut Tx) {
        let Some(dialog) = self.figma_import.link_dialog.as_mut() else {
            return;
        };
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
        self.start_figma_import(Source::Link(link, token), Destination::Pages);
    }

    fn start_figma_import(&mut self, source: Source, into: Destination) {
        self.start_figma_import_at(source, into, self.editor().map(Target::of));
    }

    fn start_figma_import_at(&mut self, source: Source, into: Destination, target: Option<Target>) {
        if self.figma_import.job.is_some() {
            self.figma_error("A Figma import is already running.".into());
            return;
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        let worker = match source {
            Source::Clipboard(html) => sheet_render::workers::spawn_background(move || {
                let _ = sender.send((None, sheet_figma::from_clipboard(&html)));
            }),
            source => std::thread::Builder::new()
                .name("sheet-figma-import".into())
                .spawn(move || {
                    sheet_render::workers::background_thread();
                    if let Source::Link(link, token) = source {
                        let _ = sender.send((None, sheet_figma::fetch(&link, &token)));
                    } else if let Source::Files(paths) = source {
                        for path in paths {
                            let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
                            let imported = sheet_render::workers::background(|| sheet_figma::from_path(&path));
                            if sender.send((name, imported)).is_err() {
                                break;
                            }
                        }
                    }
                }).map(|_| ()),
        };
        match worker {
            Ok(_) => {
                self.figma_import.job = Some(Job {
                    target,
                    into,
                    receiver,
                    received: false,
                    imported: 0,
                    failures: 0,
                    reports: Vec::new(),
                });
                if let Some(editor) = self.editor_mut() {
                    editor.status = Some("Reading Figma layers…".into());
                    editor.figma_report = None;
                } else if let Screen::Home(home) = &mut self.screen {
                    home.error = None;
                }
            }
            Err(err) => self.figma_error(format!("Couldn't start the Figma import ({err}).")),
        }
    }

    fn figma_error(&mut self, reason: String) {
        match &mut self.screen {
            Screen::Editor(editor) => {
                editor.status = Some(reason.clone());
                editor.figma_report = Some(Report {
                    summary: reason,
                    details: Vec::new(),
                });
            }
            Screen::Home(home) => home.error = Some(reason),
        }
    }

    pub fn poll_figma_import(&mut self, tx: &mut Tx) -> bool {
        let Some(job) = &mut self.figma_import.job else {
            return false;
        };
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
                return false;
            }
            Err(TryRecvError::Disconnected) => {
                if let Some(job) = self.figma_import.job.take() {
                    if !job.received {
                        self.figma_error("The Figma import stopped before it could read any layers. Try importing a saved .fig file.".into());
                    } else if job.imported + job.failures > 1 {
                        self.finish_figma_batch(job);
                    }
                }
                return true;
            }
        };
        let Some(mut job) = self.figma_import.job.take() else {
            return false;
        };
        self.finish_figma_file(&mut job, result.0.as_deref(), result.1, tx);
        self.figma_import.job = Some(job);
        tx.wake_after(std::time::Duration::from_millis(80));
        true
    }

    fn finish_figma_file(
        &mut self,
        job: &mut Job,
        name: Option<&str>,
        result: Result<FigmaImport, String>,
        tx: &mut Tx,
    ) {
        let new_design = job.target.is_none();
        if new_design {
            if let Err(error) = &result {
                job.failures += 1;
                job.reports.push(format!("{}: {error}", name.unwrap_or("Figma")));
                self.figma_error(error.clone());
                return;
            }
            let previous = self.editor().map(|editor| editor.design.id.clone());
            let name = result.as_ref().ok().and_then(FigmaImport::name)
                .map(str::trim).filter(|name| !name.is_empty()).unwrap_or("Untitled");
            self.create_named(name);
            let Some(editor) = self
                .editor()
                .filter(|editor| Some(&editor.design.id) != previous.as_ref())
            else {
                job.failures += 1;
                job.reports.push(format!("{name}: Couldn't create a design for the Figma import."));
                self.figma_error("Couldn't create a design for the Figma import.".into());
                return;
            };
            job.target = Some(Target::of(editor));
            crate::tabs::reveal_active(self, tx);
        }
        let Some(target) = &job.target else { return };
        let editor = match &mut self.screen {
            Screen::Editor(editor) if editor.design.id == target.design => Some(editor.as_mut()),
            _ => self
                .background
                .iter_mut()
                .find(|editor| editor.design.id == target.design)
                .map(Box::as_mut),
        };
        match (&self.db, editor) {
            (Ok(db), Some(editor))
                if editor.branch.as_ref().map(|branch| &branch.id) == target.branch.as_ref() =>
            {
                match result.and_then(|import| editor.apply_figma(db, &import, &job.into)) {
                    Ok(report) => {
                        job.imported += 1;
                        job.reports.push(format!("{}: {}", name.unwrap_or("Figma"), report.summary));
                        job.reports.extend(report.details.iter().cloned());
                        editor.figma_report = Some(report);
                    }
                    Err(reason) => {
                        job.failures += 1;
                        job.reports.push(format!("{}: {reason}", name.unwrap_or("Figma")));
                        if new_design {
                            let id = target.design.clone();
                            job.target = None;
                            self.close_tab(&id);
                            self.figma_error(reason);
                        } else {
                            editor.status = Some(reason.clone());
                            editor.figma_report = Some(Report { summary: reason, details: Vec::new() });
                        }
                    }
                }
            }
            _ => {
                let reason = "The import's design or branch was closed. Reopen it and import again.";
                job.failures += 1;
                job.reports.push(format!("{}: {reason}", name.unwrap_or("Figma")));
                self.figma_error(reason.into());
            }
        }
    }

    fn finish_figma_batch(&mut self, job: Job) {
        let summary = format!("Imported {} Figma files. {} failed.", job.imported, job.failures);
        let editor = job.target.as_ref().and_then(|target| {
            match &mut self.screen {
                Screen::Editor(ed) if ed.design.id == target.design => Some(ed.as_mut()),
                _ => self.background.iter_mut().find(|ed| ed.design.id == target.design).map(Box::as_mut),
            }
        });
        if let Some(ed) = editor {
            ed.status = Some(if job.imported > 1 {
                format!("{summary} Use File → Review Component Links to connect libraries.")
            } else {
                format!("{summary} See the import report in Export.")
            });
            ed.figma_report = Some(Report { summary, details: job.reports });
        } else {
            self.figma_error(format!("{summary} {}", job.reports.join(" ")));
        }
    }

}

impl Editor {
    fn apply_figma(
        &mut self,
        db: &Db,
        import: &FigmaImport,
        into: &Destination,
    ) -> Result<Report, String> {
        let placement = || match into {
            Destination::Pages => Placement::Pages,
            Destination::Selection { page, origin } => Placement::Selection {
                page: page.as_deref(),
                origin: *origin,
            },
        };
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
        for _ in 0..2 {
            let plan = import.plan(&self.doc, placement(), &sources)?;
            let root = plan
                .roots
                .into_iter()
                .next()
                .ok_or("No Figma layers were selected for import.")?;
            let mut tx = Transaction::new("Import from Figma", plan.operations);
            tx.figma = Some(Box::new(plan.sources));
            let branch = self.branch.as_ref().map(|branch| branch.id.as_str());
            match db
                .apply_import(&self.design.id, branch, self.revision(), &tx, &assets)
                .map_err(|err| err.to_string())?
            {
                Applied::Applied {
                    revision,
                    document,
                    inverse,
                    ..
                } => {
                    self.accept_commit(db, revision, document);
                    self.record_undo(inverse);
                    self.reveal_figma_root(&root, into);
                    if !assets.is_empty() {
                        self.refresh_assets(db);
                    }
                    details.extend(plan.warnings);
                    let summary = format!(
                        "Imported {} Figma layers. {} use auto layout.",
                        plan.layer_count, plan.flex_count
                    );
                    self.status = Some(if details.is_empty() {
                        summary.clone()
                    } else {
                        format!("{summary} See the import report in Export.")
                    });
                    return Ok(Report { summary, details });
                }
                Applied::Stale { .. } | Applied::Duplicate { .. } => {
                    self.reload(db);
                }
            }
        }
        Err(
            "The design kept changing during import. Try again after the other edits settle."
                .into(),
        )
    }

    fn reveal_figma_root(&mut self, root: &str, into: &Destination) {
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

pub fn link_dialog(t: &Theme, dialog: &LinkDialog) -> El {
    let url = text_input(&dialog.url, ty::SM)
        .key("figma/url")
        .w_full()
        .color(t.ink)
        .label("Figma Design URL")
        .placeholder("https://www.figma.com/design/…", t.muted_fg)
        .on_edit(|s: &mut App| match s.figma_import.link_dialog.as_mut() {
            Some(dialog) => &mut dialog.url,
            None => &mut s.scratch,
        })
        .on_submit(App::submit_figma_link);
    let token_hint = if configured_token().is_some() {
        "Leave blank to use FIGMA_TOKEN."
    } else {
        "Create a token in Figma’s security settings with file_content:read access."
    };
    let token = text_input(&dialog.token, ty::SM)
        .key("figma/token")
        .w_full()
        .color(t.ink)
        .label("Figma personal access token")
        .on_edit(|s: &mut App| match s.figma_import.link_dialog.as_mut() {
            Some(dialog) => &mut dialog.token,
            None => &mut s.scratch,
        })
        .on_submit(App::submit_figma_link);
    let mut content = col()
        .w(460.0)
        .padding(20.0)
        .gap(14.0)
        .child(label("Import Figma Link", ty::HEADING, t.ink))
        .child(
            col()
                .w_full()
                .gap(5.0)
                .child(label("Figma Design URL", ty::SM, t.ink))
                .child(field_input(t, url, "figma/url").h(34.0)),
        )
        .child(
            col()
                .w_full()
                .gap(5.0)
                .child(label("Personal access token", ty::SM, t.ink))
                .child(field_input(t, token, "figma/token").h(34.0))
                .child(label(token_hint, ty::XS, t.muted_fg).wrap().w_full()),
        );
    if let Some(error) = &dialog.error {
        content = content.child(
            label(error.clone(), ty::SM, t.destructive)
                .key("figma/error")
                .wrap()
                .w_full(),
        );
    }
    content = content.child(
        row()
            .w_full()
            .justify_end()
            .gap(8.0)
            .child(
                secondary(t, "figma/cancel", "Cancel").on_press(|s: &mut App| {
                    s.figma_import.link_dialog = None;
                }),
            )
            .child(primary(t, "figma/submit", "Import").on_press(App::submit_figma_link)),
    );
    modal(t, "figma/link-dialog", content, |_| {})
        .role("dialog")
        .label("Import Figma Link")
        .modal(false, |s: &mut App| s.figma_import.link_dialog = None)
}

pub fn controls(t: &Theme, report: Option<&Report>) -> El {
    let mut body = col().w_full().gap(6.0);
    if let Some(report) = report {
        body = body.child(secondary(t, "figma/review", "Review component links…").on_press(crate::relink::open));
        body = body.child(label("Import", ty::LABEL, t.muted_fg)).child(label(report.summary.clone(), ty::SM, t.ink).wrap().w_full());
        for detail in report.details.iter().take(100) {
            body = body.child(label(detail.clone(), ty::XS, t.muted_fg).wrap().w_full());
        }
        if report.details.len() > 100 {
            body = body.child(label(
                format!("{} more import notes.", report.details.len() - 100),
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
    fn figma_link_dialog_masks_tokens_and_rejects_invalid_links_before_import() {
        let app = App::init_at(":memory:".into(), true);
        let mut rt = Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
        rt.update(|app, tx| {
            app.show_figma_link_dialog(tx);
            let dialog = app.figma_import.link_dialog.as_mut().expect("link dialog");
            assert!(dialog.token.is_secure());
            dialog.url = TextEdit::new("https://example.com/design/file");
            app.submit_figma_link(tx);
            let dialog = app.figma_import.link_dialog.as_ref().expect("invalid link stays editable");
            assert!(dialog.error.is_some());
            assert!(app.figma_import.job.is_none());
        });
    }

    #[test]
    fn figma_import_from_home_opens_a_design_after_the_first_success() {
        let app = App::init_at(":memory:".into(), true);
        let mut rt = Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
        let (sender, receiver) = mpsc::sync_channel(1);
        rt.state.figma_import.job = Some(Job {
            target: None,
            into: Destination::Pages,
            receiver,
            received: false,
            imported: 0,
            failures: 0,
            reports: Vec::new(),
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
        sender.send((Some("good.fig".into()), Ok(imported))).unwrap();
        drop(sender);
        rt.update(|app, tx| assert!(app.poll_figma_import(tx)));
        rt.update(|app, tx| {
            app.poll_figma_import(tx);
        });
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
    fn review_links_in_the_editor_and_undo() {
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
        rt.update(crate::relink::open);
        let mut time = 0.;
        for key in ["relink/import/0", "relink/import/1", "relink/group/0", "relink/group/0", "relink/apply"] {
            let start = std::time::Instant::now();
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
            assert_eq!(sheet_model::Document::parse(&document.to_json()).unwrap(), *document);
            let undo = document.apply(&inverse).unwrap();
            assert_eq!(undo.document.instances, before.instances);
            assert_eq!(undo.document.nodes, before.nodes);
            assert_eq!(undo.document.apply(&undo.inverse).unwrap().document, *document);
        });
    }

    #[test]
    #[ignore = "requires a published Figma .fig with at least 50 auto-layout frames and embedded images"]
    fn figma_reference_import_saves_large_file_and_images_under_ten_seconds() {
        use std::time::Instant;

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
