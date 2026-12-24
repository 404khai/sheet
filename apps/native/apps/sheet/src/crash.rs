//! Tells people why Sheet closed on Windows. Release builds there have no console, so a panic or
//! a failed start would otherwise end the app with nothing on screen.

use std::path::Path;

/// Reports every panic. Release builds abort on one, whichever thread it is on.
pub fn install() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        report(&info.to_string());
    }));
}

/// Saves `reason` to `crash.log` beside the database, then shows it until dismissed.
pub fn report(reason: &str) {
    let log = sheet_db::default_path().with_file_name("crash.log");
    let saved = match save(&log, reason) {
        Ok(()) => tr!("Details are in {{0}}. Attach that file when you report this.", log.display()),
        Err(error) => tr!("The details could not be saved to {{0}} ({{1}}). Copy this message when you report it.", log.display(), error),
    };
    let dialog = rune::MessageDialog::error(tr!("Sheet has to close"))
        .title("Sheet")
        .detail(tr!("{{0}}\n\n{{1}}\n\nhttps://github.com/DeepanshuMishraa/sheet/issues", reason, saved));
    // A dialog runs a message loop. On its own thread it can't call back into the window that
    // just failed, whose state may be half changed.
    let shown = std::thread::Builder::new().name("sheet-crash".into()).spawn(move || dialog.show());
    if let Ok(shown) = shown {
        let _ = shown.join();
    }
}

fn save(log: &Path, reason: &str) -> std::io::Result<()> {
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(log, format!("Sheet {} on {}\n\n{reason}\n", env!("CARGO_PKG_VERSION"), std::env::consts::ARCH))
}
