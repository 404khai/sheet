//! Reading registries. A kit is hundreds of small files on one server, so they share one HTTP/2
//! connection where the server has it.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::stream::{FuturesUnordered, StreamExt};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::redirect::Policy;
use reqwest::{Client, StatusCode, Url, Version};
use serde_json::Value;
use sheet_render::images::public_address;

const MAX_BYTES: usize = 16 << 20;
/// Files asked for at once over one connection, and over a connection each.
const TOGETHER: usize = 60;
const APART: usize = 24;
/// How long a file may take before it is asked for again over a new connection. A lost packet
/// can hold up everything that shares a connection, for as long as it lives.
const PATIENCE: Duration = Duration::from_secs(1);
const TRIES: usize = 4;

/// Names that lead only to public addresses.
struct Public;

impl Resolve for Public {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if found.is_empty() || found.iter().any(|a| !public_address(a.ip())) {
                return Err("it is not a public address".into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// Whether a public reader may ask `url`. Names are looked up later, by [`Public`].
fn public(url: &Url) -> bool {
    let ip = match url.host() {
        Some(url::Host::Ipv4(ip)) => IpAddr::V4(ip),
        Some(url::Host::Ipv6(ip)) => IpAddr::V6(ip),
        Some(url::Host::Domain(_)) => return true,
        None => return false,
    };
    public_address(ip)
}

#[derive(Clone)]
pub(crate) struct Reader {
    /// The connections in use, and how often they were given up for new ones.
    line: Arc<Mutex<(usize, Client)>>,
    local: bool,
}

/// `local` also reaches this computer and its network, also when a public address redirects.
fn client(local: bool) -> Result<Client, String> {
    let mut client = Client::builder().user_agent("Sheet").no_proxy().timeout(Duration::from_secs(20)).connect_timeout(Duration::from_secs(8));
    if !local {
        client = client.dns_resolver(Arc::new(Public)).redirect(Policy::custom(|next| {
            if next.previous().len() >= 5 { next.error("it redirects without end") }
            else if public(next.url()) { next.follow() }
            else { next.error("it is not a public address") }
        }));
    }
    client.build().map_err(|e| format!("Sheet could not start a connection ({e})."))
}

/// What an address answered, and how many files its server should be asked for at once.
pub(crate) struct Answer {
    pub json: Value,
    pub at_once: usize,
}

impl Reader {
    /// `local` allows addresses on this computer and its network.
    pub fn new(local: bool) -> Result<Reader, String> {
        Ok(Reader { line: Arc::new(Mutex::new((0, client(local)?))), local })
    }

    /// The connections to use now. New ones replace the ones that let a try at `stalled` down,
    /// unless another file already saw to it.
    fn line(&self, stalled: Option<usize>) -> Result<(usize, Client), String> {
        let mut line = self.line.lock().unwrap_or_else(PoisonError::into_inner);
        if stalled == Some(line.0) {
            *line = (line.0 + 1, client(self.local)?);
        }
        Ok(line.clone())
    }

    pub async fn get(&self, address: &str) -> Result<Answer, String> {
        let url = Url::parse(address).map_err(|_| format!("{address} is not a web address."))?;
        if !self.local && !public(&url) {
            return Err(format!("{address} is not a public address. Add this kit on the computer that can reach it."));
        }
        // An earlier try may still answer first: some servers are only slow.
        let mut tries = FuturesUnordered::new();
        let mut stalled = None;
        for left in (0..TRIES).rev() {
            let (line, client) = self.line(stalled)?;
            stalled = Some(line);
            tries.push(ask(client, &url));
            loop {
                let answer = if left == 0 { tries.next().await } else {
                    match tokio::time::timeout(PATIENCE, tries.next()).await { Ok(answer) => answer, Err(_) => break }
                };
                match answer {
                    Some(Ok(answer)) => return Ok(answer),
                    Some(Err(Failure::Refused(reason))) => return Err(reason),
                    Some(Err(Failure::Lost(reason))) if left == 0 && tries.is_empty() => return Err(reason),
                    Some(Err(Failure::Lost(_))) if left == 0 => {}
                    Some(Err(Failure::Lost(_))) | None => break,
                }
            }
        }
        Err(format!("{address} could not be reached. Check the address and your connection."))
    }
}

/// A file that never arrived may on another try. One the server refused will not.
enum Failure {
    Lost(String),
    Refused(String),
}

async fn ask(client: Client, url: &Url) -> Result<Answer, Failure> {
    let lost = |e: reqwest::Error| {
        let why = if e.is_timeout() { "it took too long" } else if e.is_connect() { "no connection" } else { "the connection was lost" };
        Failure::Lost(format!("{url} could not be reached ({why}). Check the address and your connection."))
    };
    let mut response = client.get(url.clone()).header("Accept", "application/json").send().await.map_err(lost)?;
    match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(Failure::Refused(format!("{url} needs a sign-in, which Sheet does not support yet."))),
        code if !code.is_success() => return Err(Failure::Refused(format!("{url} answered {}.", code.as_u16()))),
        _ => {}
    }
    let at_once = if response.version() == Version::HTTP_2 { TOGETHER } else { APART };
    let mut bytes = Vec::new();
    while let Some(part) = response.chunk().await.map_err(lost)? {
        if bytes.len() + part.len() > MAX_BYTES {
            return Err(Failure::Refused(format!("{url} is over 16 MB.")));
        }
        bytes.extend_from_slice(&part);
    }
    let json = serde_json::from_slice(&bytes).map_err(|_| Failure::Refused(format!("{url} is a web page, not a shadcn registry.")))?;
    Ok(Answer { json, at_once })
}

/// Runs a read to its end on this thread.
pub(crate) fn wait<T>(work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| format!("Sheet could not start a connection ({e})."))?.block_on(work)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_public_reader_stays_off_this_computer_and_its_network() {
        let reader = Reader::new(false).expect("reader");
        for address in ["http://127.0.0.1:9/registry.json", "http://[::1]:9/registry.json", "http://192.168.1.1/r.json", "http://169.254.169.254/r.json", "http://localhost:9/r.json"] {
            assert!(wait(reader.get(address)).is_err_and(|e| e.contains("public") || e.contains("no connection")), "{address}");
        }
    }
}
