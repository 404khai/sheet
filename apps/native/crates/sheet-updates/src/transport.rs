use std::time::Duration;

use rune_update::transport::{HttpRequest, HttpResponse, Transport, TransportError};
use ureq::OrAnyStatus;

/// GitHub redirects both the manifest and the archive to a host with several addresses.
/// Rune's built-in client can spend the entire connect timeout on the first address.
/// ureq splits the remaining connect budget between attempts, keeping another route open.
pub(super) struct ReleaseTransport(ureq::Agent);

impl ReleaseTransport {
    pub(super) fn new() -> Self {
        Self(Self::client().build())
    }

    fn client() -> ureq::AgentBuilder {
        ureq::AgentBuilder::new().https_only(true).try_proxy_from_env(true).timeout_connect(Duration::from_secs(4))
    }
}

impl Transport for ReleaseTransport {
    fn get(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let mut get = self.0.get(&request.url).set("Accept-Encoding", "identity");
        if let Some(timeout) = request.timeout {
            get = get.timeout(timeout);
        }
        for (name, value) in &request.headers {
            get = get.set(name, value);
        }
        // Leave status handling, ETag revalidation and streaming verification to Rune.
        // The redirect URL can contain a temporary credential, so never log it.
        let response = get.call().or_any_status().map_err(|error| match error.kind() {
            ureq::ErrorKind::InsecureRequestHttpsOnly | ureq::ErrorKind::TooManyRedirects => {
                TransportError::RedirectRefused(error.kind().to_string())
            }
            _ => TransportError::Network(error.kind().to_string()),
        })?;
        let headers = response
            .headers_names()
            .into_iter()
            .filter_map(|name| response.header(&name).map(|value| (name, value.to_owned())))
            .collect();
        Ok(HttpResponse { status: response.status(), headers, body: response.into_reader() })
    }
}

#[cfg(test)]
mod tests;
