use std::sync::Arc;

use rune::{AppHandle, El, QuitReason, Tx, col, el, row};
use rune_update::machine::View;
use rune_update::service::{Answer, QuitDecision, Ticket, UpdaterService};

use crate::App;
use crate::settings::{Section, setting};
use crate::theme::Theme;
use crate::widgets::{Notice, ghost, primary, secondary, switch, toast_with};

pub fn init() {
    rune_update::macos::run_if_asked(|| None);
    let banner = if cfg!(debug_assertions) {
        concat!("Sheet Dev ", env!("CARGO_PKG_VERSION"))
    } else {
        concat!("Sheet ", env!("CARGO_PKG_VERSION"), " (stable)")
    };
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--version") {
        println!("{banner}");
        std::process::exit(0);
    }
    rune::handoff::Handoff::new().stage_warm_banner(banner).init();
    if !cfg!(debug_assertions) && !rune::is_headless() && std::env::var_os("RUNE_DIRS_ROOT").is_none() {
        let cache = crate::settings::home().join("Library/Caches").join(sheet_updates::BUNDLE_ID);
        rune::handoff::ask_image_pages(Some(&cache));
    }
}

pub struct Updates {
    pub service: UpdaterService,
    pending: Option<Ticket>,
    dismissed: Option<String>,
    install_failed: bool,
}

impl Updates {
    pub fn start(automatic: bool, handle: AppHandle<App>) -> Option<Self> {
        let quit = handle.clone();
        let service = sheet_updates::start(
            automatic,
            Arc::new(move |_, reply| {
                quit.request_quit_then(QuitReason::Update, move |approved| {
                    reply(if approved { QuitDecision::Approved } else { QuitDecision::Cancelled });
                });
            }),
            move || handle.wake(),
        )?;
        Some(Self { service, pending: None, dismissed: None, install_failed: false })
    }

    pub fn check(&mut self) {
        if self.pending.is_none()
            && !matches!(self.service.snapshot().state, View::Disabled | View::Installing(_) | View::Ready(_))
        {
            self.pending = Some(self.service.check());
        }
    }

    pub fn poll(&mut self, tx: &mut Tx, about_open: bool) -> bool {
        let progress = self.service.progress_revision();
        let changed = self.service.poll();
        if self.service.take_apply_error().is_some() {
            self.install_failed = true;
        }
        if let Some(ticket) = self.pending
            && let Some(answer) = self.service.take_answer(ticket)
        {
            self.pending = None;
            if let Answer::Installed(Err(why)) = answer {
                tx.cancel_quit();
                self.install_failed = why != "Update cancelled";
            }
        }
        if self.install_failed
            && let Some(failure) = self.service.failed_apply()
            && let View::Ready(version) | View::Installed(version) = &self.service.snapshot().state
            && rune_update::feed::compare_semver(version, &failure.version) == Some(std::cmp::Ordering::Greater)
        {
            self.install_failed = false;
        }
        if self.service.take_handoff_quit() {
            tx.quit();
        }
        if about_open && self.available() != self.dismissed.as_deref() {
            self.dismiss();
        }
        changed || (about_open && self.service.progress_revision() != progress)
    }

    fn available(&self) -> Option<&str> {
        match &self.service.snapshot().state {
            View::Ready(v) | View::DownloadRequired(v) | View::Installed(v) => Some(v),
            _ => None,
        }
    }

    fn dismiss(&mut self) {
        self.dismissed = self.available().map(str::to_owned);
    }

    pub fn settings(&self, t: &Theme, automatic: bool) -> El {
        let snap = self.service.snapshot();
        let line = if self.install_failed {
            "Sheet couldn’t install the update. Try again or download it manually.".into()
        } else {
            match &snap.state {
                View::Starting | View::Idle => "Check GitHub for a newer version of Sheet.".into(),
                View::Disabled => "Updates are unavailable for this installation.".into(),
                View::Checking => "Checking for updates…".into(),
                View::Downloading(v) => match snap.progress {
                    Some(p) if !p.step.downloads() => format!("Preparing Sheet {v}…"),
                    Some(p) if p.total > 0 => format!("Downloading Sheet {v} · {:.0}%", 100.0 * p.fraction().unwrap_or_default()),
                    _ => format!("Downloading Sheet {v}…"),
                },
                View::UpToDate => "You’re up to date.".into(),
                View::Installed(v) => format!("Restart to use Sheet {v}."),
                View::Ready(v) if self.service.installs_on_quit() => format!("Sheet {v} will install when you quit."),
                View::Ready(v) => format!("Sheet {v} is ready to install."),
                View::DownloadRequired(v) => {
                    format!("Sheet {v} is available. Install it in Applications to enable in-app updates.")
                }
                View::Installing(v) => format!("Installing Sheet {v}…"),
                View::Error(_) => "Couldn’t check or download the update. Try again or download it manually.".into(),
            }
        };
        let download = || {
            secondary(t, "settings/update/open", "Download").on_press(|_: &mut App, tx: &mut Tx| {
                let _ = tx.open_url(&format!("{}/latest/download/Sheet.dmg", sheet_updates::RELEASES));
            })
        };
        let control = match snap.state {
            View::Ready(_) | View::Installed(_) => {
                primary(t, "settings/update/restart", "Restart now").on_press(App::restart_to_update)
            }
            View::DownloadRequired(_) => download(),
            View::Disabled => return setting(t, "Updates", &line, el()),
            View::Checking | View::Downloading(_) | View::Installing(_) => {
                secondary(t, "settings/update/check", "Check now").disabled(true).opacity(0.5)
            }
            _ => secondary(t, "settings/update/check", "Check now").on_press(App::check_for_updates),
        };
        let fallback =
            (self.install_failed || matches!(snap.state, View::Error(_))) && !matches!(snap.state, View::DownloadRequired(_));
        let control = if fallback { row().gap(6.0).child(download()).child(control) } else { control };
        let toggle = switch(t, "settings/update/automatic", "Automatic updates", automatic, |app, enabled, _| {
            app.set_prefs(|p| p.automatic_updates = enabled);
            if let Some(updates) = &mut app.updates {
                updates.service.set_auto_check_enabled(enabled);
                updates.service.set_install_on_quit(enabled);
                if enabled {
                    updates.check();
                }
            }
        });
        col().w_full().child(setting(t, "Updates", &line, control)).child(setting(
            t,
            "Automatic updates",
            "Download in the background and install when you quit Sheet.",
            toggle,
        ))
    }
}

impl App {
    pub fn show_updates(&mut self) {
        self.open_settings();
        if let Some(st) = &mut self.settings {
            st.section = Section::Updates;
            st.messages.clear();
        }
        if let Some(updates) = &mut self.updates {
            updates.dismiss();
        }
    }

    fn restart_to_update(&mut self, tx: &mut Tx) {
        self.with_editor(|ed, db| ed.commit_canvas_text(db));
        if let Ok(db) = &self.db {
            for ed in &mut self.background {
                ed.commit_canvas_text(db);
            }
        }
        if let Some(ed) =
            self.editor().into_iter().chain(self.background.iter().map(Box::as_ref)).find(|ed| ed.canvas_text.is_some())
        {
            let message = format!("Finish or discard the unsaved text edit in “{}” before restarting.", ed.design.name);
            if let Some(st) = &mut self.settings {
                st.messages = vec![message];
            }
            return;
        }
        let Some(updates) = &mut self.updates else { return };
        match updates.service.snapshot().state {
            View::Installed(_) => tx.request_relaunch_with_reason(QuitReason::Update),
            View::Ready(_) if updates.pending.is_none() => {
                updates.install_failed = false;
                updates.pending = Some(updates.service.install());
            }
            _ => {}
        }
    }
}

pub fn notice(app: &App, t: &Theme) -> Option<El> {
    let updates = app.updates.as_ref()?;
    let version = updates.available()?;
    if app.settings.is_some() || app.onboarding.is_some() || updates.dismissed.as_deref() == Some(version) {
        return None;
    }
    let action = ghost(t, "updates/review", "Review").on_press(App::show_updates);
    let message = format!("Sheet {version} is available.");
    let card = toast_with(t, "updates/notice", &message, Notice::Info, Some(action), |app| {
        if let Some(updates) = &mut app.updates {
            updates.dismiss();
        }
    });
    Some(el().pin(None, Some(64.0), Some(20.0), None).child(card))
}

#[cfg(test)]
mod tests;
