use std::time::Duration;

use rune_update::transport::{HttpRequest, HttpResponse, Transport, TransportError};
use ureq::config::ConfigBuilder;
use ureq::tls::{RootCerts, TlsConfig};
use ureq::typestate::AgentScope;
use ureq::{Agent, Error};

/// GitHub redirects both the manifest and the archive to a host with several addresses.
/// Rune's built-in client can spend the entire connect timeout on the first address.
/// ureq splits the remaining connect budget between attempts, keeping another route open.
pub(super) struct ReleaseTransport(Agent);

impl ReleaseTransport {
    pub(super) fn new() -> Self {
        Self(Self::client().build().into())
    }

    fn client() -> ConfigBuilder<AgentScope> {
        // ureq reads the environment proxy and checks NO_PROXY again on each redirect.
        Agent::config_builder()
            .https_only(true)
            .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
            .http_status_as_error(false)
            .max_redirects(5)
            .timeout_connect(Some(Duration::from_secs(4)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
    }
}

impl Transport for ReleaseTransport {
    fn get(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        // Rune's overall deadline includes the streamed archive. Only the response
        // headers have the shorter deadline above.
        let mut get = self.0.get(request.url.as_str()).config().timeout_global(request.timeout).build();
        get = get.header("Accept-Encoding", "identity");
        for (name, value) in &request.headers {
            get = get.header(name.as_str(), value.as_str());
        }
        // Leave status handling, ETag revalidation and streaming verification to Rune.
        // The redirect URL can contain a temporary credential, so never log it.
        let response = get.call().map_err(|error| match error {
            Error::RequireHttpsOnly(_) => TransportError::RedirectRefused("Update requests require HTTPS".into()),
            Error::TooManyRedirects | Error::RedirectFailed => TransportError::RedirectRefused(error.to_string()),
            Error::Timeout(phase) => TransportError::Network(format!("Update request timed out during {phase}")),
            Error::Tls(_) | Error::Rustls(_) | Error::TlsRequired => TransportError::Tls("Update TLS connection failed".into()),
            Error::Io(e) => TransportError::Io(e.kind().to_string()),
            Error::HostNotFound | Error::ConnectionFailed | Error::InvalidProxyUrl => TransportError::Network(error.to_string()),
            _ => TransportError::Network("Update request failed".into()),
        })?;
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned())))
            .collect();
        Ok(HttpResponse { status: response.status().as_u16(), headers, body: Box::new(response.into_body().into_reader()) })
    }
}

#[cfg(test)]
mod tests;
