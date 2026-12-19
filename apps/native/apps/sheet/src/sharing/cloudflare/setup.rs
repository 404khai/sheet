//! One private connector per sharing address. Only the
//! explicit first-use action may write. Later shares verify and reuse them.
use std::path::Path;
use serde_json::{Value, json};
use super::{Api, Cli, Tunnel, hostname, route, tunnel, valid_tunnel_id};

pub(super) const PORT: u16 = 44107;

#[derive(Clone)]
pub(crate) struct Zone {
    pub name: String,
    id: String,
}

pub(crate) struct Domain {
    pub host: String,
    zone: String,
    connector: String,
}

impl Zone {
    pub fn address(&self, input: &str) -> Result<Domain, &'static str> {
        let label = input.trim();
        if label.is_empty() { return Err("Enter a subdomain."); }
        if label.contains('.') || label.contains('/') { return Err("Enter only the part before the domain, such as review."); }
        if !super::valid_label(label) {
            return Err("Use 1–63 letters, numbers or hyphens. Start and end with a letter or number.");
        }
        let label = label.to_ascii_lowercase();
        let host = format!("{label}.{}", self.name);
        if !hostname(&host) { return Err("This address is too long. Try a shorter subdomain."); }
        // Preserve the original connector for sheet.<domain>. Other addresses
        // get their own route so changing the prefix never replaces one.
        let connector = if label == "sheet" { format!("sheet-desktop-{}", self.id) }
            else { format!("sd-{}-{label}", self.id) };
        Ok(Domain { host, zone: self.id.clone(), connector })
    }
}

#[derive(Clone)]
pub(crate) struct Saved {
    pub cli: Cli,
    pub account: String,
    pub host: String,
    pub tunnel: String,
}

fn valid_id(s: &str) -> bool { s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()) }

impl Saved {
    fn parse(data: &Value) -> Option<Self> {
        // The original library-wide setting had only account, host and tunnel.
        let cli = match data["cli"].as_str() {
            Some("wrangler") => Cli::Wrangler,
            Some("cf") | None => Cli::Cf,
            _ => return None,
        };
        let account = data["account"].as_str().filter(|s| valid_id(s))?;
        let host = data["host"].as_str().filter(|s| hostname(s) && s.split_once('.').is_some_and(|(_, zone)| hostname(zone)))?;
        let tunnel = data["tunnel"].as_str().filter(|s| valid_tunnel_id(s))?;
        Some(Self { cli, account: account.into(), host: host.into(), tunnel: tunnel.into() })
    }

    fn load(path: &Path) -> Option<Value> {
        let bytes = std::fs::read(path.with_extension("sharing.json")).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn read(path: &Path, design: &str) -> Option<Self> {
        let data = Self::load(path)?;
        Self::parse(data["designs"].get(design).unwrap_or(&data))
    }

    // A second tab can start on an already verified connection without
    // preparing a connector. Keep an explicit choice on that tab intact.
    pub fn remember_live(path: &Path, design: &str, host: &str) -> Result<(), String> {
        let Some(data) = Self::load(path) else { return Ok(()) };
        if data["designs"].get(design).is_some() { return Ok(()); }
        let addresses = data["designs"].as_object().into_iter().flat_map(|map| map.values());
        if let Some(saved) = std::iter::once(&data).chain(addresses)
            .find(|entry| entry["host"] == host).and_then(Self::parse) {
            saved.save(path, design, false)?;
        }
        Ok(())
    }

    pub(super) fn save(&self, path: &Path, design: &str, set_default: bool) -> Result<(), String> {
        let record = json!({"cli":self.cli.name(), "account":self.account, "host":self.host, "tunnel":self.tunnel});
        let mut data = Self::load(path).filter(Value::is_object).unwrap_or_else(|| json!({}));
        if !set_default && data["designs"][design] == record { return Ok(()); }
        if !data["designs"].is_object() { data["designs"] = json!({}); }
        data["designs"][design] = record.clone();
        if set_default || Self::parse(&data).is_none() {
            let designs = data["designs"].take();
            data = record;
            data["designs"] = designs;
        }
        sheet_setup::write_atomic(&path.with_extension("sharing.json"), &data.to_string())
            .map_err(|_| "The domain is ready, but Sheet could not save it. Check write access to your library folder and retry.".into())
    }
}

fn empty(data: &Value) -> bool {
    let config = &data["config"];
    let Some(fields) = config.as_object() else { return false };
    fields.keys().all(|key| matches!(key.as_str(), "ingress" | "warp-routing"))
        && (config["warp-routing"].is_null() || config["warp-routing"] == json!({"enabled":false}))
        && config["ingress"] == json!([{"service":"http_status:404"}])
}

fn rules(host: &str) -> Value {
    json!({"config":{"ingress":[
        {"hostname":host, "service":format!("http://127.0.0.1:{PORT}")},
        {"service":"http_status:404"}
    ], "warp-routing":{"enabled":false}}})
}

fn matches_domain(config: &Value, host: &str) -> bool {
    route(config).is_some_and(|r| r.host == host && r.port == PORT)
}

fn check_dns(records: &Value, host: &str, target: Option<&str>) -> Result<bool, String> {
    match records.as_array().map(Vec::as_slice) {
        Some([]) => Ok(false),
        Some([r]) if r["type"] == "CNAME" && r["name"] == host && r["proxied"] == true
            && target.is_some_and(|t| r["content"] == t) => Ok(true),
        _ => Err(format!("{host} is already in use. Try a different subdomain. No record was replaced.")),
    }
}

impl Api<'_> {
    pub(super) fn domains(&self, account: &str) -> Result<Vec<Zone>, String> {
        let mut domains = vec![];
        for page in 1..=100 {
            let data = self.get(&["zones", "list", "--account-id", account, "--status", "active", "--per-page", "50", "--page", &page.to_string()],
                &format!("zones?account.id={account}&status=active&per_page=50&page={page}"),
                "Could not list domains. Grant Zone Read access in Cloudflare and retry.")?;
            let rows = data.as_array().ok_or("Could not read your domains. Check Zone Read access.")?;
            for row in rows {
                let (Some(id), Some(name)) = (row["id"].as_str(), row["name"].as_str()) else { continue };
                if row["account"]["id"] == account && row["status"] == "active" && hostname(name) && valid_id(id) {
                    domains.push(Zone { name: name.to_ascii_lowercase(), id: id.into() });
                }
            }
            if rows.len() < 50 { break; }
        }
        if domains.is_empty() {
            return Err("No active domains in this account. Add a domain to Cloudflare or sign in to another account.".into());
        }
        Ok(domains)
    }

    pub(super) fn status(&self, id: &str) -> Result<Tunnel, String> {
        let help = "Could not open your saved address. Sign in with cf auth login or wrangler login, then retry. If you removed the tunnel, choose Edit address.";
        let row = self.get(&["tunnels", "get", id], &format!("cfd_tunnel/{id}"), help)?;
        let mut t = tunnel(&row).filter(|t| t.id == id).ok_or(help)?;
        if t.running && super::connector::stopped_here(&row["connections"]) { t.running = false; }
        Ok(t)
    }

    pub(super) fn check_route(&self, saved: &Saved) -> Result<(), String> {
        if !matches_domain(&self.config(&saved.tunnel)?, &saved.host) {
            return Err(format!("The route for {} has changed. Check the domain in Cloudflare or choose another one.", saved.host));
        }
        Ok(())
    }

    pub(super) fn setup(&self, domain: &Domain) -> Result<Tunnel, String> {
        let Domain { host, zone, connector: name } = domain;
        // Find only Sheet's dedicated connector, including after interrupted setup.
        let data = self.get(&["tunnels", "list", "--tun-types", "cfd_tunnel", "--is-deleted", "false", "--name", name],
            &format!("cfd_tunnel?is_deleted=false&name={name}"),
            "Could not check this sharing address. Check Cloudflare Tunnel Read permission and retry.")?;
        let conflict = "A different service is using the Sheet connector. Check Cloudflare or choose another domain.";
        let existing = match data.as_array().map(Vec::as_slice) {
            Some([]) => None,
            Some([row]) => Some(tunnel(row).filter(|t| t.name == *name).ok_or(conflict)?),
            _ => return Err(conflict.into()),
        };
        let records = self.get(&["dns", "records", "list", "--zone", zone, "--name", host],
            &format!("zones/{zone}/dns_records?name={host}"), "Check DNS Read access for this domain and retry.")?;
        let target = existing.as_ref().map(|t| format!("{}.cfargotunnel.com", t.id));
        let linked = check_dns(&records, host, target.as_deref())?;
        let (selected, configured) = match existing {
            Some(t) => {
                let config = self.config(&t.id)?;
                let configured = matches_domain(&config, host);
                if !configured && (t.running || !empty(&config)) { return Err(conflict.into()); }
                (t, configured)
            }
            None => {
                let help = "Could not create a Sheet connector. Check Cloudflare Tunnel Write permission and retry.";
                let body = json!({"name":name, "config_src":"cloudflare"});
                let row = self.request(&["tunnels", "create"], "cfd_tunnel", Some(("POST", &body)), help)?;
                let id = row["id"].as_str().filter(|id| valid_tunnel_id(id)).ok_or(help)?;
                // A new tunnel may have no configuration to read yet.
                (Tunnel { id: id.into(), name: name.clone(), running: false }, false)
            }
        };
        let id = &selected.id;
        if !configured {
            let help = "Could not save the Sheet route. Check Cloudflare Tunnel Write access and retry.";
            let data = self.request(&["tunnels", "config", "update", id], &format!("cfd_tunnel/{id}/configurations"),
                Some(("PUT", &rules(host))), help)?;
            if !matches_domain(&data, host) { return Err(help.into()); }
        }
        if !linked {
            let record = json!({"type":"CNAME","name":host,"content":format!("{id}.cfargotunnel.com"),"proxied":true,"ttl":1});
            self.request(&["dns", "records", "create", "--zone", zone], &format!("zones/{zone}/dns_records"),
                Some(("POST", &record)), &format!("Could not confirm DNS creation for {host}. Check DNS Write access and retry."))?;
        }
        Ok(selected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subdomains_are_validated_before_preparing_cloudflare_changes() {
        let zone = Zone { id: "a".repeat(32), name: "example.org".into() };
        let original = zone.address("sheet").expect("default");
        assert_eq!(original.connector, format!("sheet-desktop-{}", zone.id));
        let custom = zone.address("  Review-2  ").expect("custom");
        assert_eq!(custom.host, "review-2.example.org");
        assert_ne!(custom.connector, original.connector);
        assert_eq!(custom.connector, zone.address("review-2").expect("retry").connector);
        assert!(zone.address(&"a".repeat(63)).is_ok());
        for bad in ["", "  ", "-a", "a-", "with spaces", "a_b", "*", "review.example.org", "https://review", "a/b", "a?b", "💡", &"a".repeat(64)] {
            assert!(zone.address(bad).is_err(), "{bad}");
        }
        let long = Zone { name: format!("{}.{}.{}.com", "a".repeat(63), "b".repeat(63), "c".repeat(63)), ..zone };
        assert!(long.address(&"d".repeat(63)).is_err());
    }

    #[test]
    fn only_an_exact_proxied_record_can_be_reused() {
        let host = "sheet.example.org";
        let target = "test.cfargotunnel.com";
        let mut existing = json!([{"type":"CNAME","name":host,"content":target,"proxied":true}]);
        assert_eq!(check_dns(&json!([]), host, None), Ok(false));
        assert_eq!(check_dns(&existing, host, Some(target)), Ok(true));
        assert!(check_dns(&existing, host, None).is_err());
        assert!(check_dns(&existing, host, Some("other.cfargotunnel.com")).is_err());
        existing[0]["proxied"] = json!(false);
        assert!(check_dns(&existing, host, Some(target)).is_err());
    }

    #[test]
    fn remembers_each_design_address_and_cli_without_credentials() {
        let dir = tempfile::tempdir().expect("data");
        let db = dir.path().join("sheet.db");
        for (design, host, cli) in [("one", "sheet.example.org", Cli::Wrangler), ("two", "review-2.example.org", Cli::Cf)] {
            let saved = Saved { cli, account: "a".repeat(32), host: host.into(), tunnel: "01234567-1234-1234-1234-abcdef012345".into() };
            saved.save(&db, design, true).expect("save address");
            let value = Saved::read(&db, design).expect("address");
            assert_eq!(value.host, saved.host);
            assert_eq!(value.tunnel, saved.tunnel);
            assert!(value.cli == cli);
        }
        let first = Saved::read(&db, "one").expect("earlier design");
        assert_eq!(first.host, "sheet.example.org");
        assert!(first.cli == Cli::Wrangler);
        first.save(&db, "one", false).expect("reuse");
        assert_eq!(Saved::read(&db, "new").expect("default").host, "review-2.example.org");
        Saved::remember_live(&db, "new", &first.host).expect("second tab");
        assert_eq!(Saved::read(&db, "new").expect("pinned").host, first.host);
        Saved::remember_live(&db, "two", &first.host).expect("preserve choice");
        assert_eq!(Saved::read(&db, "two").expect("explicit choice").host, "review-2.example.org");
        let file = db.with_extension("sharing.json");
        let data: Value = serde_json::from_slice(&std::fs::read(&file).expect("read")).expect("json");
        assert_eq!(data.as_object().expect("object").len(), 5);
        assert_eq!(data["designs"]["one"], json!({"cli":"wrangler", "host":first.host, "account":first.account, "tunnel":first.tunnel}));
        std::fs::write(&file, "{}").expect("invalid");
        assert!(Saved::read(&db, "one").is_none());
    }

    #[test]
    fn only_a_blank_tunnel_can_be_configured() {
        let mut base = json!({"config":{"ingress":[{"service":"http_status:404"}]}});
        assert!(empty(&base));
        base["config"]["warp-routing"] = json!({"enabled":true});
        assert!(!empty(&base));
        base["config"]["warp-routing"]["enabled"] = json!(false);
        assert!(empty(&base));
        base["config"]["originRequest"] = json!({"httpHostHeader":"custom"});
        assert!(!empty(&base));
        let configured = rules("sheet.example.org");
        assert!(!empty(&configured));
        let route = route(&configured).expect("dedicated route");
        assert_eq!(route.host, "sheet.example.org");
        assert_eq!(route.port, PORT);
    }
}
