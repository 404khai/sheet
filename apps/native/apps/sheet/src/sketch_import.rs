//! Sketch files import synchronously into the active design as one undo step.
//! Unsupported Sketch features are listed in the import report.

use rune::FileHandle;
use sheet_db::Db;
use sheet_model::Transaction;
use sheet_sketch::Placement;

use crate::{App, Screen};

fn set_status(app: &mut App, message: String) {
    match &mut app.screen {
        Screen::Home(home) => home.error = Some(message),
        Screen::Editor(editor) => editor.status = Some(message),
    }
}

pub(crate) fn choose_file(app: &mut App, tx: &mut rune::Tx) {
    if app.figma_import.is_importing() {
        set_status(app, "Wait for the current import to finish, then import the Sketch file.".into());
        return;
    }
    let options = rune::FileDialogOptions {
        title: tr!("Import Sketch File").into(),
        ..Default::default()
    }
    .filter("Sketch", &["sketch"]);
    crate::files::pick_into(
        tx,
        options,
        |s: &mut App, picked, tx| {
            if let Err(error) = picked {
                set_status(s, format!("Couldn't open the file dialog ({error})."));
                return None;
            }
            if s.editor().is_none() {
                s.create();
                crate::tabs::reveal_active(s, tx);
            }
            Some(())
        },
        |s, _, files, _| {
            if s.figma_import.is_importing() {
                set_status(s, "Wait for the Figma import to finish, then import the Sketch file.".into());
                return;
            }
            s.with_editor(|editor, db| editor.open_sketch_files(db, &files));
        },
    );
}

impl crate::editor::Editor {
    pub(crate) fn open_sketch_files(&mut self, db: &Db, files: &[FileHandle]) {
        let mut problems = Vec::new();
        let mut opened = 0;
        let mut reports = Vec::new();
        let multiple = files.len() > 1;
        for file in files {
            let name = file.name();
            let bytes = match file.read_bytes() {
                Ok(bytes) => bytes,
                Err(error) => {
                    problems.push(format!("{name} could not be read ({error})"));
                    continue;
                }
            };
            if self.open_sketch(db, name, &bytes) {
                opened += 1;
                if multiple {
                    let mut report = self.figma_report.take().unwrap_or_default();
                    if report.summary.is_empty() {
                        report.summary = self.status.clone().unwrap_or_default();
                    }
                    reports.push(report);
                }
            } else if let Some(status) = self.status.take() {
                problems.push(format!("{name}: {status}"));
            }
        }
        if multiple && opened > 0 {
            let warnings: Vec<String> = reports.iter().flat_map(|report| report.details.iter().cloned()).collect();
            let summary = format!("Imported {opened} Sketch files.");
            self.status = Some(if warnings.is_empty() {
                summary.clone()
            } else {
                format!("{summary} See the import report in Export.")
            });
            self.figma_report = (!warnings.is_empty()).then(|| {
                let details = reports
                    .iter()
                    .flat_map(|report| {
                        std::iter::once(report.summary.clone()).chain(report.details.iter().cloned())
                    })
                    .collect();
                crate::figma_import::Report { summary, details, ..Default::default() }
            });
        }
        if !problems.is_empty() {
            self.status = Some(format!("{}. {opened} other file(s) opened.", problems.join("; ")));
        }
    }

    pub(crate) fn open_sketch(&mut self, db: &Db, name: &str, bytes: &[u8]) -> bool {
        let import = match sheet_sketch::from_named(name, bytes) {
            Ok(import) => import,
            Err(error) => {
                self.status = Some(error);
                return false;
            }
        };
        let plan = match import.plan(&self.doc, Placement::Pages) {
            Ok(plan) => plan,
            Err(error) => {
                self.status = Some(format!("{name}: {error}"));
                return false;
            }
        };
        if plan.operations.is_empty() {
            self.status = Some(format!("{name} had no Sketch layers to import."));
            return false;
        }
        let Some(inverse) = self.commit_with_assets(
            db,
            &Transaction::new("Import from Sketch", plan.operations),
            &[],
            false,
        ) else {
            return false;
        };
        self.record_undo(inverse);
        if let Some(root) = plan.roots.first().filter(|root| self.doc.nodes.contains_key(*root)).cloned() {
            self.reveal(&root);
        }
        let summary = format!("Imported {} Sketch layers from {name}.", plan.layer_count);
        if plan.warnings.is_empty() {
            self.status = Some(summary);
            self.figma_report = None;
        } else {
            self.status = Some(format!("{summary} See the import report in Export."));
            self.figma_report = Some(crate::figma_import::Report {
                summary,
                details: plan.warnings,
                ..Default::default()
            });
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sketch_files_import_into_a_design_and_report_warnings() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/sheet-sketch/fixtures/sample.sketch");
        let bytes = std::fs::read(&path).expect("fixture");
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let mut imported = false;
        let mut added = 0;
        let mut page_name = String::new();
        let mut report_warnings = Vec::new();
        app.with_editor(|editor, db| {
            let before = editor.doc.nodes.len();
            imported = editor.open_sketch(db, "sample.sketch", &bytes);
            added = editor.doc.nodes.len().saturating_sub(before);
            page_name = editor.doc.pages()[0].name.clone();
            report_warnings = editor
                .figma_report
                .as_ref()
                .map(|report| report.details.clone())
                .unwrap_or_default();
        });
        assert!(imported);
        assert!(added >= 8, "expected the card frame, shapes and text to be inserted");
        assert_eq!(page_name, "Screens");
        assert!(report_warnings.iter().any(|warning| warning.contains("gradient fill omitted")));
    }

    #[test]
    fn multiple_sketch_files_keep_every_warning_and_show_the_new_page() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/sheet-sketch/fixtures/sample.sketch");
        let handles = vec![FileHandle::from_path(&path), FileHandle::from_path(&path)];
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let mut pages = 0;
        let mut current_page = None;
        let mut second_page = None;
        let mut gradient_warnings = 0;
        app.with_editor(|editor, db| {
            editor.open_sketch_files(db, &handles);
            let list = editor.doc.pages();
            pages = list.len();
            second_page = list.get(1).and_then(|page| page.id.clone());
            current_page = editor.page.clone();
            gradient_warnings = editor
                .figma_report
                .as_ref()
                .map(|report| report.details.iter().filter(|warning| warning.contains("gradient fill omitted")).count())
                .unwrap_or_default();
        });
        assert_eq!(pages, 2);
        assert!(second_page.is_some());
        assert_eq!(current_page, second_page, "the imported page should be shown");
        assert_eq!(gradient_warnings, 2, "both files' warnings should remain in the report");
    }
}
