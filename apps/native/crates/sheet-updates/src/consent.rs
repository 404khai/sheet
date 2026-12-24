//! Asks before downloading. Rune's updater stages a release as soon as a check finds one; this
//! wraps the platform so a found release is only offered until the person accepts it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rune_update::feed::{ChannelSwitch, Feed};
use rune_update::machine::Target;
use rune_update::platform::{LastApplyFailure, Platform, Report};

/// A release the last check found and did not download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    pub digest: Option<String>,
}

impl Offer {
    /// Whether both are the same build. A rebuild of one version has another digest; where
    /// either digest is unknown, the version has to do.
    fn same_build(&self, other: &Offer) -> bool {
        self.version == other.version
            && match (&self.digest, &other.digest) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => true,
            }
    }
}

#[derive(Default)]
struct State {
    offer: Option<Offer>,
    accepted: Option<Offer>,
}

/// Whether the person agreed to download, shared between the app and the updater's thread.
/// Acceptance covers one build: it can be retried, but another release has to be offered first.
#[derive(Clone, Default)]
pub struct Consent(Arc<Mutex<State>>);

impl Consent {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn offer(&self) -> Option<Offer> {
        self.state().offer.clone()
    }

    /// Accepts the offered release, which the next check then downloads. False when `version`,
    /// the one the person saw, is no longer on offer.
    pub fn accept(&self, version: &str) -> bool {
        let mut state = self.state();
        let Some(offer) = state.offer.clone().filter(|offer| offer.version == version) else { return false };
        state.accepted = Some(offer);
        true
    }

    /// The version the person accepted.
    pub fn accepted(&self) -> Option<String> {
        self.state().accepted.as_ref().map(|offer| offer.version.clone())
    }

    /// Whether the release on offer is the accepted one.
    pub fn covers_offer(&self) -> bool {
        let state = self.state();
        state.offer.as_ref().zip(state.accepted.as_ref()).is_some_and(|(offer, accepted)| offer.same_build(accepted))
    }

    pub fn withdraw(&self) -> Option<String> {
        self.state().accepted.take().map(|offer| offer.version)
    }
}

/// A platform whose checks report "up to date" for a release nobody has accepted, leaving it in
/// [`Consent::offer`]. Releases that only open a download page pass through.
pub struct AskFirst {
    inner: Arc<dyn Platform>,
    consent: Consent,
    replaceable: Box<dyn Fn() -> bool + Send + Sync>,
}

impl AskFirst {
    pub fn new(inner: Arc<dyn Platform>, consent: Consent) -> Self {
        Self { inner, consent, replaceable: Box::new(|| true) }
    }

    /// Installs only while `replaceable` holds, asking again each time. Otherwise a found release
    /// is offered as a download.
    pub fn only_if(self, replaceable: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self { replaceable: Box::new(replaceable), ..self }
    }

    fn check_replaceable(&self) -> Result<(), String> {
        if (self.replaceable)() { Ok(()) } else { Err("Sheet's folder holds other files. Move them out, or download the update".into()) }
    }
}

impl Platform for AskFirst {
    fn check(&self) -> Result<Option<Target>, String> {
        let found = self.inner.check()?;
        let digest = self.inner.pending_version_digest();
        let mut state = self.consent.state();
        match found {
            Some(Target::Restart(version)) if !(self.replaceable)() => {
                state.offer = None;
                Ok(Some(Target::External { version, url: crate::download_page() }))
            }
            Some(Target::Restart(version)) => {
                let digest = digest.filter(|(v, _)| *v == version).and_then(|(_, digest)| digest);
                let offer = Offer { version, digest };
                if state.accepted.as_ref().is_some_and(|accepted| accepted.same_build(&offer)) {
                    state.offer = None;
                    return Ok(Some(Target::Restart(offer.version)));
                }
                // An update already downloaded stays ready: the updater keeps it on `None`.
                state.offer = Some(offer);
                Ok(None)
            }
            found => {
                state.offer = None;
                Ok(found)
            }
        }
    }

    fn version(&self) -> &str {
        self.inner.version()
    }
    fn stage(&self, report: Report<'_>) -> Result<(), String> {
        self.inner.stage(report)
    }
    fn install(&self) -> Result<(), String> {
        self.check_replaceable()?;
        self.inner.install()
    }
    fn install_with_click_epoch_us(&self, click: Option<u64>) -> Result<(), String> {
        self.check_replaceable()?;
        self.inner.install_with_click_epoch_us(click)
    }
    fn relaunches(&self) -> bool {
        self.inner.relaunches()
    }
    fn supports_install_on_quit(&self) -> bool {
        self.inner.supports_install_on_quit()
    }
    fn installs_on_quit(&self) -> bool {
        self.inner.installs_on_quit()
    }
    fn install_on_quit(&self) {
        match self.check_replaceable() {
            Ok(()) => self.inner.install_on_quit(),
            Err(why) => eprintln!("sheet: the update was not installed ({why})"),
        }
    }
    fn auto_install(&self) -> bool {
        self.inner.auto_install()
    }
    fn external(&self) -> bool {
        self.inner.external()
    }
    fn external_install(&self, url: &str) -> Result<(), String> {
        self.inner.external_install(url)
    }
    fn external_install_system(&self, url: &str) -> Result<(), String> {
        self.inner.external_install_system(url)
    }
    fn fallback_download_url(&self) -> Option<String> {
        self.inner.fallback_download_url()
    }
    fn has_staged(&self) -> bool {
        self.inner.has_staged()
    }
    fn take_last_error(&self) -> Option<String> {
        self.inner.take_last_error()
    }
    fn peek_last_apply_failure(&self) -> Option<LastApplyFailure> {
        self.inner.peek_last_apply_failure()
    }
    fn clear_last_apply_failure(&self) {
        self.inner.clear_last_apply_failure();
    }
    fn take_last_apply_failure(&self) -> Option<LastApplyFailure> {
        self.inner.take_last_apply_failure()
    }
    fn pending_version_digest(&self) -> Option<(String, Option<String>)> {
        self.inner.pending_version_digest()
    }
    fn staged_digest(&self) -> Option<String> {
        self.inner.staged_digest()
    }
    fn is_install_intact(&self) -> bool {
        self.inner.is_install_intact()
    }
    fn stage_allows_external_fallback(&self) -> bool {
        self.inner.stage_allows_external_fallback()
    }
    fn cancel_in_flight(&self) {
        self.inner.cancel_in_flight();
    }
    fn resolve_feed_channel(
        &self,
        channel: &str,
        switch: ChannelSwitch,
        feed: Option<&Arc<dyn Feed>>,
    ) -> Option<Result<Arc<dyn Feed>, String>> {
        self.inner.resolve_feed_channel(channel, switch, feed)
    }
    fn set_feed_channel(&self, channel: &str, switch: ChannelSwitch, feed: Option<Arc<dyn Feed>>) -> Result<(), String> {
        self.inner.set_feed_channel(channel, switch, feed)
    }
}
