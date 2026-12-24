use std::sync::Arc;

use rune::{AppHandle, QuitReason, Tx};
use rune_update::machine::View;
use rune_update::platform::StageStep;
use rune_update::service::{Answer, QuitDecision, Ticket, UpdaterService};
use sheet_updates::Consent;

use crate::App;
use crate::update_toast::{Phase, Work};

pub fn init() {
    sheet_updates::run_if_asked();
    let banner = if cfg!(debug_assertions) {
        concat!("Sheet Dev ", env!("CARGO_PKG_VERSION"))
    } else {
        sheet_updates::BANNER
    };
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--version") {
        println!("{banner}");
        std::process::exit(0);
    }
    rune::handoff::Handoff::new().stage_warm_banner(banner).init();
    #[cfg(target_os = "macos")]
    if !cfg!(debug_assertions) && !rune::is_headless() && std::env::var_os("RUNE_DIRS_ROOT").is_none() {
        let cache = crate::settings::home().join("Library/Caches").join(sheet_updates::BUNDLE_ID);
        rune::handoff::ask_image_pages(Some(&cache));
    }
}

/// What the last check the person asked for came to, when it left nothing to install.
#[derive(Debug, PartialEq)]
enum Outcome {
    Current,
    Failed(String),
}

pub struct Updates {
    pub service: UpdaterService,
    /// Holds a found release back until the person accepts it.
    consent: Consent,
    /// The check, download or install the person is waiting on.
    pending: Option<Ticket>,
    outcome: Option<Outcome>,
    install_failed: bool,
}

impl Updates {
    pub fn start(automatic: bool, handle: AppHandle<App>) -> Option<Self> {
        let quit = handle.clone();
        let (service, consent) = sheet_updates::start(
            automatic,
            Arc::new(move |_, reply| {
                quit.request_quit_then(QuitReason::Update, move |approved| {
                    reply(if approved { QuitDecision::Approved } else { QuitDecision::Cancelled });
                });
            }),
            move || handle.wake(),
        )?;
        Some(Self::new(service, consent))
    }

    fn new(service: UpdaterService, consent: Consent) -> Self {
        Self { service, consent, pending: None, outcome: None, install_failed: false }
    }

    pub fn set_automatic(&mut self, enabled: bool) {
        self.service.set_auto_check_enabled(enabled);
    }

    pub fn set_focused(&mut self, focused: bool) {
        self.service.set_app_focused(focused);
    }

    pub fn check(&mut self) {
        self.outcome = None;
        match self.service.snapshot().state {
            View::Disabled => {
                self.outcome = Some(Outcome::Failed("Updates are unavailable for this installation. Download the latest version instead.".into()));
            }
            View::Installing(_) | View::Ready(_) => {}
            _ if self.pending.is_none() => {
                self.install_failed = false;
                self.pending = Some(self.service.check());
            }
            _ => {}
        }
    }

    /// Downloads the offered release. Progress shows until it is ready to restart into.
    pub fn accept(&mut self, version: &str) {
        if self.consent.accept(version) {
            self.check();
        }
    }

    /// Whether a downloaded release waits for a restart.
    pub fn staged(&self) -> bool {
        matches!(self.service.snapshot().state, View::Ready(_) | View::Installed(_))
    }

    pub fn poll(&mut self, tx: &mut Tx) {
        self.service.poll();
        if self.service.take_apply_error().is_some() {
            self.install_failed = true;
        }
        if let Some(ticket) = self.pending
            && let Some(answer) = self.service.take_answer(ticket)
        {
            self.pending = None;
            match answer {
                Answer::Installed(Err(why)) => {
                    tx.cancel_quit();
                    self.install_failed = why != "Update cancelled";
                }
                Answer::Checked(View::Error(why)) => {
                    eprintln!("sheet: the update check or download failed ({why})");
                    self.outcome = Some(Outcome::Failed("Check your connection and try again, or download it yourself.".into()));
                }
                // "Update now" landed while an earlier check was still running, and that check
                // answered before it could know. Ask once more, now that the download is wanted.
                Answer::Checked(View::UpToDate) if self.consent.covers_offer() => {
                    self.pending = Some(self.service.check());
                }
                Answer::Checked(View::UpToDate) => {
                    // Another release replaced the accepted one: offer it afresh.
                    if self.consent.offer().is_some() {
                        self.consent.withdraw();
                    }
                    self.outcome = Some(Outcome::Current);
                }
                Answer::Installed(Ok(())) | Answer::Checked(_) => {}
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
    }

    pub fn phase(&self) -> Option<Phase> {
        let snap = self.service.snapshot();
        if self.install_failed && !matches!(snap.state, View::Installing(_)) {
            return Some(Phase::Failed { title: tr!("Couldn’t install the update"), detail: "Your current version still works. Try again, or download it yourself.".into() });
        }
        match &snap.state {
            View::Downloading(version) => {
                let work = match snap.progress {
                    Some(p) if matches!(p.step, StageStep::Downloading { .. }) => Work::Downloading { done: p.downloaded, total: p.total },
                    Some(_) => Work::Unpacking,
                    None => Work::Starting,
                };
                Some(Phase::Working { version: version.clone(), work })
            }
            View::Installing(version) => Some(Phase::Restarting { version: version.clone() }),
            View::Ready(version) | View::Installed(version) => Some(Phase::Ready { version: version.clone() }),
            View::DownloadRequired(version) => {
                Some(Phase::Offer { version: version.clone(), page: Some(sheet_updates::download_page()) })
            }
            View::Starting | View::Checking if self.pending.is_some() => Some(match self.consent.accepted() {
                Some(version) => Phase::Working { version, work: Work::Starting },
                None => Phase::Checking,
            }),
            _ => match &self.outcome {
                Some(Outcome::Failed(detail)) => {
                    let title = if self.consent.accepted().is_some() { tr!("Couldn’t download the update") } else { tr!("Couldn’t check for updates") };
                    Some(Phase::Failed { title, detail: detail.clone() })
                }
                outcome => self.offered(outcome.is_some()).or_else(|| outcome.as_ref().map(|_| Phase::Current)),
            },
        }
    }

    /// The release waiting for a yes. One that crashed on its last launch is only offered to
    /// someone who asks.
    fn offered(&self, asked: bool) -> Option<Phase> {
        let offer = self.consent.offer()?;
        let crashed = self.service.failed_apply().is_some_and(|f| f.is_quarantined(&offer.version, offer.digest.as_deref()));
        (asked || !crashed).then_some(Phase::Offer { version: offer.version, page: None })
    }

    /// Closes the card. A failure takes the "yes" back, and returns what would show in its place.
    pub fn dismiss(&mut self) -> Option<Phase> {
        let failed = std::mem::take(&mut self.install_failed) | matches!(self.outcome.take(), Some(Outcome::Failed(_)));
        if !failed {
            return None;
        }
        match &self.service.snapshot().state {
            View::Ready(version) | View::Installed(version) => Some(Phase::Ready { version: version.clone() }),
            _ => {
                let version = self.consent.withdraw().or_else(|| self.consent.offer().map(|offer| offer.version))?;
                Some(Phase::Offer { version, page: None })
            }
        }
    }
}

impl App {
    pub fn restart_to_update(&mut self, tx: &mut Tx) {
        self.update_toast.blocked = None;
        self.with_editor(|ed, db| ed.commit_canvas_text(db));
        if let Ok(db) = &self.db {
            for ed in &mut self.background {
                ed.commit_canvas_text(db);
            }
        }
        if let Some(ed) =
            self.editor().into_iter().chain(self.background.iter().map(Box::as_ref)).find(|ed| ed.canvas_text.is_some())
        {
            self.update_toast.blocked =
                Some(format!("Finish or discard the unsaved text edit in “{}” before restarting.", ed.design.name));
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
        self.refresh_update_toast();
    }
}

#[cfg(test)]
mod tests;
