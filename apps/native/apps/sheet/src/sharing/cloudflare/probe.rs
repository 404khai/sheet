//! Verify this listener over the public hostname before issuing a link.
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::OnceLock;
use std::time::Duration;
use rune::time::Instant;
use serde_json::Value;
use ureq::OrAnyStatus;

fn answers(host: &str, data: &Value) -> Vec<SocketAddr> {
    if data["Status"] != 0 || data["TC"] == true { return vec![]; }
    data["Answer"].as_array().into_iter().flatten().filter_map(|row| {
        if row["type"] != 1 || !row["name"].as_str()?.trim_end_matches('.').eq_ignore_ascii_case(host) {
            return None;
        }
        let ip = row["data"].as_str()?.parse::<Ipv4Addr>().ok()?;
        if ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_documentation()
            || matches!(ip.octets(), [0 | 224.., ..] | [100, 64..=127, ..] | [198, 18..=19, ..]) {
            return None;
        }
        Some(SocketAddr::from((ip, 443)))
    }).collect()
}

fn public_dns(host: &str) -> io::Result<Vec<SocketAddr>> {
    let response = super::http(3).build()
        .get("https://cloudflare-dns.com/dns-query").query("name", host).query("type", "A")
        .set("Accept", "application/dns-json").call().map_err(io::Error::other)?;
    let data = serde_json::from_reader(response.into_reader().take(64 * 1024))?;
    Ok(answers(host, &data))
}

fn resolve(
    fresh: bool,
    system: impl FnOnce() -> io::Result<Vec<SocketAddr>>,
    public: impl FnOnce() -> io::Result<Vec<SocketAddr>>,
) -> io::Result<Vec<SocketAddr>> {
    // Query public DNS first immediately after creating a record. Looking up
    // a new name too early can leave macOS caching NXDOMAIN for minutes.
    if fresh { return public().or_else(|_| system()); }
    match system() {
        Ok(addrs) if !addrs.is_empty() => Ok(addrs),
        _ => public(),
    }
}

fn client(host: &str, fresh: bool) -> ureq::Agent {
    let host = host.to_owned();
    let cached = OnceLock::<Vec<SocketAddr>>::new();
    super::http(6)
        .resolver(move |netloc: &str| {
            // Keep the original URL, Host header and TLS certificate checks.
            if netloc.strip_suffix(":443") != Some(&host) {
                return Err(io::Error::other("Unexpected sharing hostname"));
            }
            if let Some(addrs) = cached.get() { return Ok(addrs.clone()); }
            let addrs = resolve(fresh, || super::system_addresses(netloc), || public_dns(&host))?;
            if !addrs.is_empty() { let _ = cached.set(addrs.clone()); }
            Ok(addrs)
        }).build()
}

pub(in crate::sharing) fn verify(host: &str, expected: &str, fresh: bool, active: impl Fn() -> bool) -> Result<(), String> {
    let agent = client(host, fresh);
    let url = format!("https://{host}/.well-known/sheet-viewer");
    let until = Instant::now() + Duration::from_secs(35);
    while active() {
        let response = agent.get(&url).set("Cache-Control", "no-cache").call().or_any_status();
        let reason = match response {
            Ok(r) => match r.status() {
                200 => {
                    let mut body = String::new();
                    if r.into_reader().take(64).read_to_string(&mut body).is_ok() && body == expected {
                        return Ok(());
                    }
                    return Err(format!("{host} reached a different viewer. Stop sharing on the other computer or choose another address."));
                }
                300..=399 | 401 | 403 => return Err(format!("{host} blocked or redirected the check (HTTP {}). Check Cloudflare Access and redirect rules, then retry.", r.status())),
                502 => "Cloudflare couldn’t reach Sheet on this computer (HTTP 502). Check the route to 127.0.0.1:44107 and retry.".into(),
                530 => format!("Cloudflare couldn’t connect to the tunnel for {host} (HTTP 530). Check that cloudflared can connect from this network and retry."),
                code => format!("{host} returned HTTP {code}. Check the Cloudflare route and retry."),
            },
            Err(e) if e.kind() == ureq::ErrorKind::Dns =>
                format!("Couldn’t resolve {host}. Check the proxied DNS record in Cloudflare, then retry. Your address is saved."),
            Err(_) => format!("Couldn’t connect securely to {host}. Check your network and the Cloudflare certificate, then retry."),
        };
        if Instant::now() >= until { return Err(reason); }
        std::thread::sleep(Duration::from_millis(600));
    }
    Err("Sharing cancelled.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_negative_system_cache_does_not_block_a_public_address() {
        let data = json!({"Status":0, "Answer":[
            {"name":"review.example.org.", "type":1, "data":"104.16.1.2"},
            {"name":"review.example.org.", "type":1, "data":"127.0.0.1"},
            {"name":"review.example.org.", "type":1, "data":"192.168.0.4"},
            {"name":"other.example.org.", "type":1, "data":"104.16.2.3"}
        ]});
        let public = || Ok(answers("review.example.org", &data));
        let expected = vec![SocketAddr::from(([104, 16, 1, 2], 443))];
        assert_eq!(resolve(false, || Err(io::ErrorKind::NotFound.into()), public).expect("fallback"), expected);
        assert_eq!(resolve(false, || Ok(vec![]), public).expect("empty cache"), expected);
        assert_eq!(resolve(true, || panic!("premature local lookup"), public).expect("new record"), expected);
        assert_eq!(resolve(false, public, || panic!("unnecessary fallback")).expect("system DNS"), expected);
        assert!(answers("review.example.org", &json!({"Status":3,"Answer":data["Answer"]})).is_empty());
    }
}
