//! Files that come from and go to the person's computer. The desktop has dialogs and paths; a
//! browser has uploads and downloads, whose contents arrive later.

use rune::{El, FileDialogError, FileDialogOptions, FileHandle, Tx};

use crate::App;
#[cfg(not(target_arch = "wasm32"))]
use crate::editor::Request;

#[cfg(not(target_arch = "wasm32"))]
mod place {
    use super::*;

    pub fn pick(tx: &mut Tx, options: FileDialogOptions, then: impl FnOnce(&mut App, Picked, &mut Tx) + Send + 'static) {
        tx.open_files(options, move |s: &mut App, result, tx| {
            then(s, result.map(|paths| paths.map(|paths| paths.into_iter().map(FileHandle::from_path).collect())), tx);
        });
    }

    pub fn on_drop<T: Send + 'static>(
        el: El, begin: impl Fn(&mut App, usize, Option<[f32; 2]>, &mut Tx) -> T + Send + Sync + 'static,
        then: impl Fn(&mut App, T, Vec<FileHandle>, &mut Tx) + Send + Sync + 'static,
    ) -> El {
        el.on_drop_files(move |s: &mut App, paths, tx| {
            let at = tx.drop_point().map(|p| [p.x, p.y]);
            let begun = begin(s, paths.len(), at, tx);
            then(s, begun, paths.iter().map(FileHandle::from_path).collect(), tx);
        })
    }

    pub fn pick_into<T: Send + 'static>(
        tx: &mut Tx, options: FileDialogOptions, begin: impl FnOnce(&mut App, Result<usize, FileDialogError>, &mut Tx) -> Option<T> + Send + 'static,
        then: impl FnOnce(&mut App, T, Vec<FileHandle>, &mut Tx) + Send + 'static,
    ) {
        pick(tx, options, move |s, result, tx| match result {
            Ok(Some(files)) => if let Some(begun) = begin(s, Ok(files.len()), tx) { then(s, begun, files, tx); },
            Ok(None) => {}
            Err(e) => { begin(s, Err(e), tx); }
        });
    }

    pub fn save(_: &mut App, tx: &mut Tx, name: String, bytes: Vec<u8>, _: &'static str) {
        let options = FileDialogOptions { title: tr!("Export").into(), file_name: Some(name), ..Default::default() };
        tx.save_file(options, move |s: &mut App, result, _| {
            let message = match result {
                Ok(Some(path)) => Some(match std::fs::write(&path, &bytes) {
                    Ok(()) => notice!("Exported {{0}}.", path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()),
                    Err(e) => notice!("Could not write {{0}} ({{1}}).", path.display(), e),
                }),
                Ok(None) => None,
                Err(err) => Some(notice!("The save dialog could not open ({{0}}).", err)),
            };
            if let Some(e) = s.editor_mut() {
                e.set_notice(message);
            }
        });
    }

    pub fn save_all(_: &mut App, tx: &mut Tx, made: Made) {
        let files = made.files;
        let options = FileDialogOptions { title: tr!("Export layer to folder").into(), ..Default::default() };
        tx.open_folder(options, move |s: &mut App, result, _| {
            let message = match result {
                Ok(Some(dir)) => {
                    let failed: Vec<String> = files.iter()
                        .filter_map(|(name, bytes)| write(&dir, name, bytes).err().map(|e| format!("{name} ({e})")))
                        .collect();
                    Some(if failed.is_empty() {
                        notice!("Exported {{0}} to {{1}}.", files.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", "), dir.display())
                    } else {
                        notice!("Could not write {{0}} in {{1}}. Check the folder is writable; other files were saved.", failed.join(", "), dir.display())
                    })
                }
                Ok(None) => None,
                Err(err) => Some(notice!("The folder dialog could not open ({{0}}). Nothing was exported.", err)),
            };
            if let Some(e) = s.editor_mut() {
                e.set_notice(message);
            }
        });
    }

    fn write(dir: &std::path::Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::Write;

        let target = dir.join(name);
        let temporary = dir.join(format!(".{}.tmp", sheet_model::new_id("export")));
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temporary)?;
        let result = file.write_all(bytes);
        drop(file);
        let result = result.and_then(|()| std::fs::rename(&temporary, target));
        if result.is_err() {
            let _ = std::fs::remove_file(temporary);
        }
        result
    }

    pub fn export(s: &mut App, tx: &mut Tx, files: Vec<(String, Request)>, then: impl FnOnce(&mut App, Exported, &mut Tx) + Send + 'static) {
        let (Some(ed), Ok(db)) = (s.editor(), &s.db) else { return };
        let made = ed.export(db, files).map(|files| Made { files, images_missing: false });
        then(s, made, tx);
    }
}

#[cfg(target_arch = "wasm32")]
mod place {
    use std::sync::Arc;

    use super::*;

    /// As large as the Figma files the desktop opens.
    const MAX_FILE: u64 = 512 * 1024 * 1024;

    fn load(s: &App, files: Vec<FileHandle>, then: impl FnOnce(&mut App, Vec<FileHandle>, &mut Tx) + Send + 'static) {
        let Some(page) = &s.page else { return };
        let handle = page.handle.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let (mut read, mut problems) = (Vec::with_capacity(files.len()), Vec::new());
            for file in files {
                if file.size().is_some_and(|size| size > MAX_FILE) {
                    problems.push(format!("{} is larger than 512 MB", file.name()));
                    continue;
                }
                match file.read().await {
                    Ok(bytes) => read.push(FileHandle::from_bytes(file.name(), bytes)),
                    Err(e) => problems.push(format!("{} could not be read ({e})", file.name())),
                }
            }
            crate::web::Change::change(&handle, move |s, tx| {
                if !read.is_empty() { then(s, read, tx); }
                if !problems.is_empty() { s.show_error(format!("{}.", problems.join(". "))); }
            });
        });
    }

    pub fn pick(tx: &mut Tx, options: FileDialogOptions, then: impl FnOnce(&mut App, Picked, &mut Tx) + Send + 'static) {
        tx.pick_files(options, move |s: &mut App, result, tx| match result {
            Ok(Some(files)) => load(s, files, move |s, files, tx| then(s, Ok(Some(files)), tx)),
            other => then(s, other, tx),
        });
    }

    pub fn on_drop<T: Send + 'static>(
        el: El, begin: impl Fn(&mut App, usize, Option<[f32; 2]>, &mut Tx) -> T + Send + Sync + 'static,
        then: impl Fn(&mut App, T, Vec<FileHandle>, &mut Tx) + Send + Sync + 'static,
    ) -> El {
        let then = Arc::new(then);
        el.on_drop_file_handles(move |s: &mut App, files, tx| {
            let (at, then) = (tx.drop_point().map(|p| [p.x, p.y]), then.clone());
            let begun = begin(s, files.len(), at, tx);
            load(s, files.to_vec(), move |s, files, tx| then(s, begun, files, tx));
        })
    }

    pub fn pick_into<T: Send + 'static>(
        tx: &mut Tx, options: FileDialogOptions, begin: impl FnOnce(&mut App, Result<usize, FileDialogError>, &mut Tx) -> Option<T> + Send + 'static,
        then: impl FnOnce(&mut App, T, Vec<FileHandle>, &mut Tx) + Send + 'static,
    ) {
        tx.pick_files(options, move |s: &mut App, result, tx| match result {
            Ok(Some(files)) => if let Some(begun) = begin(s, Ok(files.len()), tx) { load(s, files, move |s, files, tx| then(s, begun, files, tx)); },
            Ok(None) => {}
            Err(e) => { begin(s, Err(e), tx); }
        });
    }

    pub fn save(s: &mut App, _: &mut Tx, name: String, bytes: Vec<u8>, note: &'static str) {
        download(s, vec![(name, bytes)], note);
    }

    pub fn save_all(s: &mut App, _: &mut Tx, made: Made) {
        let note = made.note();
        download(s, made.files, note);
    }

    fn download(s: &mut App, files: Vec<(String, Vec<u8>)>, note: &str) {
        let failed = files.iter().filter(|(name, bytes)| sheet_web::download(name, bytes).is_err()).count();
        let names = files.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ");
        s.show_error(if failed == 0 { format!("Downloaded {names}.{note}") } else { format!("The browser stopped the download of {names}. Allow downloads for this page and try again.") });
    }

    pub use crate::web::export;
}

use place::on_drop;
pub use place::{export, pick, pick_into, save, save_all};

/// The chosen files, `None` when the person changed their mind.
pub type Picked = Result<Option<Vec<FileHandle>>, FileDialogError>;
/// What an export made, or why it could not.
pub type Exported = Result<Made, String>;

/// Each file's name and contents.
pub struct Made {
    pub files: Vec<(String, Vec<u8>)>,
    /// A picture the files show could not be loaded.
    pub images_missing: bool,
}

impl Made {
    /// What to add once the files are saved.
    pub fn note(&self) -> &'static str {
        if self.images_missing { " Some pictures could not be loaded, so they are missing from it." } else { "" }
    }
}

pub trait DropFiles {
    /// Takes files dropped here. `begin` runs at once, with how many there are and where they
    /// landed in the window. A browser reads them before `then` gets them, and what `begin` gave;
    /// the design can have changed by then.
    fn on_files<T: Send + 'static>(
        self, begin: impl Fn(&mut App, usize, Option<[f32; 2]>, &mut Tx) -> T + Send + Sync + 'static,
        then: impl Fn(&mut App, T, Vec<FileHandle>, &mut Tx) + Send + Sync + 'static,
    ) -> Self;
}

impl DropFiles for El {
    fn on_files<T: Send + 'static>(
        self, begin: impl Fn(&mut App, usize, Option<[f32; 2]>, &mut Tx) -> T + Send + Sync + 'static,
        then: impl Fn(&mut App, T, Vec<FileHandle>, &mut Tx) + Send + Sync + 'static,
    ) -> Self {
        on_drop(self, begin, then)
    }
}

pub fn extension(file: &FileHandle) -> String {
    file.extension().unwrap_or_default().to_ascii_lowercase()
}
