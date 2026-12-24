//! A stand-in for Sheet: it updates itself from a local release the way Sheet does when it quits.

#![forbid(unsafe_code)]

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;

use rune_update::machine::Target;
use rune_update::platform::Platform;
use rune_update::transport::{HttpRequest, HttpResponse, Transport, TransportError};
use sheet_updates::{BANNER, Consent, Installed, VERSION, config, run_if_asked};

struct Release(PathBuf);

impl Transport for Release {
    fn get(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let name = request.url.rsplit('/').next().unwrap_or_default();
        let body = File::open(self.0.join(name)).map_err(|error| TransportError::Io(error.to_string()))?;
        Ok(HttpResponse { status: 200, headers: Vec::new(), body: Box::new(body) })
    }
}

fn main() -> Result<(), String> {
    run_if_asked();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [release, key] = args.as_slice() else {
        println!("{BANNER}");
        return Ok(());
    };
    let mut config = config(false).ok_or("no config")?;
    config.current_version = "0.0.1".into();
    config.trust.ed25519_public_keys = vec![serde_json::from_str(key).map_err(|error| error.to_string())?];
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let consent = Consent::default();
    let updater = Installed::find(exe, config, Arc::new(Release(release.into())))
        .and_then(|installed| installed.updater(consent.clone()))
        .ok_or("not updatable")?;
    if updater.check()?.is_some() || !consent.accept(VERSION) {
        return Err("the release was not offered first".into());
    }
    let found = updater.check()?;
    if found != Some(Target::Restart(VERSION.into())) {
        return Err(format!("found {found:?}"));
    }
    updater.stage(&|_, _, _| {})?;
    if let Some(late) = std::env::var_os("ADD_BEFORE_QUIT") {
        std::fs::write(late, "mine").map_err(|error| error.to_string())?;
        let found = updater.check()?;
        if !matches!(found, Some(Target::External { .. })) || updater.install().is_ok() {
            return Err(format!("still installs, found {found:?}"));
        }
    }
    updater.install_on_quit();
    Ok(())
}
