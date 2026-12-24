//! Project folders in the app: opening a folder, and
//! where the open design's files are. Syncing itself runs in `sheet-db`.
use std::path::PathBuf;

use rune::{El, Tx, col, row};
use sheet_db::repository::projects::DesignFiles;

use crate::{
    App,
    editor::Editor,
    icons::icon,
    theme::{Theme, ty},
    widgets::{ghost, icon_button, label},
};

pub fn open(_: &mut App, tx: &mut Tx) {
    tx.open_folder(rune::FileDialogOptions { title: tr!("Open a project folder").into(), ..Default::default() }, |app: &mut App, result, _| match result {
        Ok(Some(dir)) => crate::repository::open_project(app, dir),
        Ok(None) => {}
        Err(e) => app.show_error(format!("Could not open the folder picker ({e}).")),
    });
}

pub fn open_button(t: &Theme) -> El {
    ghost(t, "home/open-project", tr!("Open Folder…")).h(36.0).px(13.0)
        .on_press(open)
}

/// ⌘S. Edits are saved as they happen; this settles the files now and says where.
pub fn save(app: &mut App) {
    app.with_editor(|ed, db| ed.commit_canvas_text(db));
    let Some(ed) = app.editor_mut() else { return };
    if ed.files.as_ref().is_some_and(|f| !f.missing) {
        crate::repository::save_files(app);
    } else {
        ed.status = Some(saved_message(ed));
        ed.status_seen = None;
    }
}

pub fn saved_message(ed: &Editor) -> String {
    let Some(files) = &ed.files else { return "Saved in your library. Every edit saves automatically.".into() };
    if files.missing {
        return "Saved in your library. This branch has no files for the design; write them again from History.".into();
    }
    match (&files.error, files.place()) {
        (Some(error), _) => format!("Files not synced. {error}"),
        (None, Some(place)) => format!("Saved to {place}."),
        (None, None) => "Nothing to save yet. The files appear with your first edit.".into(),
    }
}

/// A mark beside the name when the files need attention.
#[cfg(target_os = "macos")]
pub fn badge(t: &Theme, files: &DesignFiles) -> Option<El> {
    let help = match &files.error {
        Some(error) => tr!("Files not synced. {{0}}", crate::i18n::message(error)),
        None if files.missing => tr!("This branch has no files for the design.").into(),
        None => return None,
    };
    Some(icon("alert-circle", 13.0, t.destructive).help(help))
}

pub fn show(app: &mut App, path: PathBuf) {
    let mut command = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else if cfg!(windows) { "explorer" } else { "xdg-open" });
    match command.arg(path).spawn() {
        // Reap it without holding up the window.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => app.show_error(format!("Could not open the folder ({e}).")),
    }
}

#[cfg(target_os = "macos")]
pub fn copy_path(tx: &mut Tx, path: &std::path::Path) {
    tx.copy_then(path.display().to_string(), |app: &mut App, result, _| {
        app.show_error(if result.is_ok() { "Copied folder path." } else { "Could not copy the folder path. Check clipboard access." }.into());
    });
}

fn note(t: &Theme, text: impl Into<String>) -> El {
    label(text.into(), ty::XS, t.muted_fg).wrap().w_full()
}

/// Where the design's files are.
pub fn connection(t: &Theme, ed: &Editor, files: &DesignFiles) -> El {
    let healthy = files.error.is_none() && !files.missing;
    let title = files.place().unwrap_or_else(|| files.root.file_name().unwrap_or_default().to_string_lossy().into_owned());
    let mut line = row().w_full().h(26.0).items_center().gap(6.0)
        .child(icon(if healthy { "folder" } else { "alert-circle" }, 15.0, if healthy { t.muted_fg } else { t.destructive }))
        .child(label(title.clone(), ty::MEDIUM, t.ink).truncate().min_w(0.0).grow(1.0).help_when_truncated(&title));
    if let Some(path) = files.path().filter(|_| !files.missing) {
        line = line.child(icon_button(t, "files/show", "folder-open", tr!("Show files")).label(tr!("Show files")).on_press(move |app: &mut App| show(app, path.clone())));
    }
    let group = col().key("files").w_full().gap(4.0).child(line);
    if files.missing {
        let id = ed.design.id.clone();
        return group
            .child(note(t, tr!("Not on this branch")))
            .child(ghost(t, "files/restore", tr!("Write files again")).on_press(move |app: &mut App| {
                app.with_editor(|ed, db| {
                    let result = db.restore_design_files(&id);
                    ed.refresh_files(db);
                    ed.status = Some(result.map_or_else(|e| e.to_string(), |()| saved_message(ed)));
                    ed.status_seen = None;
                });
            }));
    }
    group.children(files.error.as_ref().map(|error| label(crate::i18n::message(error), ty::XS, t.destructive).wrap().w_full()))
        .children(files.conflicted().then(|| ghost(t, "files/resolve", tr!("Resolve…")).on_press(crate::repository::resolve)))
}

/// A design outside any project, with the way in.
pub fn library_only(t: &Theme, ed: &Editor) -> El {
    let line = row().w_full().h(26.0).items_center().gap(6.0)
        .child(icon("folder", 15.0, t.muted_fg))
        .child(label(tr!("Only in your library"), ty::MEDIUM, t.ink).truncate().min_w(0.0).grow(1.0));
    let group = col().key("files").w_full().gap(4.0).child(line);
    let Some(project) = ed.nearby_project.clone() else {
        return group.child(ghost(t, "files/open-project", tr!("Open Folder…")).on_press(open));
    };
    group.child(ghost(t, "files/add", tr!("Add to {{0}}", project.name())).on_press(move |app: &mut App| {
        let root = project.root.clone();
        app.with_editor(|ed, db| {
            if let Err(e) = db.add_to_project(&ed.design.id, &root) {
                ed.status = Some(e.to_string());
                ed.status_seen = None;
            }
            ed.refresh_files(db);
        });
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_designs_join_the_current_project_and_home_shows_only_those() {
        let tmp = tempfile::tempdir().expect("project");
        let mut app = App::init_at(":memory:".into(), true);
        let local = app.db.as_ref().expect("db").create("Local").expect("local").id;
        let project = app.db.as_ref().expect("db").open_project(tmp.path()).expect("open");
        app.create();
        let id = app.editor().expect("editor").design.id.clone();
        app.with_editor(|ed, db| {
            db.rename(&id, "Landing").expect("rename");
            db.sync_projects(sheet_db::repository::projects::Scope::Edits).expect("sync");
            ed.refresh_files(db);
            assert_eq!(ed.files.as_ref().and_then(|f| f.path()), Some(project.root.join("designs/landing")));
        });
        app.close_editor();
        let listed = |app: &App| match &app.screen {
            crate::Screen::Home(h) => h.designs.iter().map(|d| d.id.clone()).collect::<Vec<_>>(),
            _ => panic!("home"),
        };
        assert_eq!(listed(&app), [id.clone()]);
        crate::breadcrumb::switch_project(&mut app, None);
        assert_eq!(listed(&app), [local]);
    }

    #[test]
    fn save_confirms_the_folder() {
        use crate::Command;
        let tmp = tempfile::tempdir().expect("project");
        let library = tempfile::tempdir().expect("library");
        let mut app = App::init_at(library.path().join("sheet.db"), true);
        app.create();
        let status = |app: &App| app.editor().and_then(|e| e.status.clone()).unwrap_or_default();
        Command::Save.run(&mut app, &mut Tx::default());
        assert!(status(&app).starts_with("Saved in your library"));

        let project = app.db.as_ref().expect("db").open_project(tmp.path()).expect("open");
        app.with_editor(|ed, db| {
            db.rename(&ed.design.id, "Error page").expect("rename");
            db.add_to_project(&ed.design.id, &project.root).expect("add");
            ed.refresh_files(db);
        });
        Command::Save.run(&mut app, &mut Tx::default());
        let end = rune::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.git_job.is_some() {
            assert!(rune::time::Instant::now() < end, "save finishes");
            crate::repository::poll(&mut app, &mut Tx::default());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(status(&app), format!("Saved to {}/designs/error-page.", project.name()));
        assert!(matches!(crate::widgets::Notice::of(&status(&app)), crate::widgets::Notice::Success));
        assert!(project.root.join("designs/error-page/document.json").is_file());
    }
}
