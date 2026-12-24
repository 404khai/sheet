//! The owner picks a domain once. Only explicit setup can change Cloudflare.
mod setup;
mod probe;
mod connector;
pub(super) use connector::Connector;
pub(super) use probe::verify;
#[cfg(test)]
mod tests;
pub(super) use setup::{Domain, Saved, Zone};
use std::env;
use std::io::Read;
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;
use rune::time::Instant;

use serde_json::Value;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Cli { Cf, Wrangler }

impl Cli {
    pub fn name(self) -> &'static str {
        match self { Self::Cf => "cf", Self::Wrangler => "wrangler" }
    }

    fn login(self) -> &'static str {
        match self { Self::Cf => "cf auth login", Self::Wrangler => "wrangler login" }
    }
}

#[derive(Clone)]
pub(super) struct Account {
    pub cli: Cli,
    pub name: String,
    id: String,
}

#[derive(Clone)]
pub(super) struct Tunnel {
    pub name: String,
    pub running: bool,
    id: String,
}

pub(super) struct Route {
    pub host: String,
    pub port: u16,
}

pub(super) enum Choices {
    Accounts(Vec<Account>),
    Domains(Account, Vec<Zone>),
}

// Finder-launched apps don't normally inherit the terminal's PATH. Include
// package manager directories for both the CLI and its node interpreter.
fn command(binary: &str) -> Command {
    let mut command = Command::new(binary);
    if let Some(home) = env::home_dir() {
        command.current_dir(&home);
        #[cfg(unix)]
        {
            let mut dirs: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default()).filter(|p| p.is_absolute()).collect();
            dirs.extend([home.join(".bun/bin"), home.join(".local/bin"), home.join(".npm-global/bin"),
                PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin"), PathBuf::from("/usr/bin")]);
            if let Ok(path) = env::join_paths(dirs) { command.env("PATH", path); }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command.stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::null()).env("CI", "1").env("NO_COLOR", "1");
    command
}

enum Failure { Missing, Timeout, Rejected, Invalid }

fn run(cli: Cli, account: Option<&str>, args: &[&str]) -> Result<Value, Failure> {
    #[cfg(not(windows))]
    let mut cmd = command(cli.name());
    // npm puts a .cmd shim next to node.exe on Windows.
    #[cfg(windows)]
    let mut cmd = command(&format!("{}.cmd", cli.name()));
    if let Some(id) = account { cmd.env("CLOUDFLARE_ACCOUNT_ID", id); }
    let mut child = cmd.args(args).stdout(Stdio::piped()).spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound { Failure::Missing } else { Failure::Rejected }
    })?;
    // Drain while waiting, including large tunnel lists. Never display raw
    // subprocess output: it may contain credentials or account details.
    let stdout = child.stdout.take().ok_or(Failure::Invalid)?;
    let reader = thread::spawn(move || serde_json::from_reader(stdout.take(8 * 1024 * 1024)));
    let deadline = Instant::now() + Duration::from_secs(18);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err(Failure::Rejected),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(40)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::Timeout);
            }
        }
    }
    reader.join().map_err(|_| Failure::Invalid)?.map_err(|_| Failure::Invalid)
}

fn accounts(cli: Cli, data: &Value) -> Result<Vec<Account>, Failure> {
    let signed_in = match cli {
        Cli::Cf => data["authenticated"] == true && data["tokenValid"] != false,
        Cli::Wrangler => data["loggedIn"] == true,
    };
    if !signed_in { return Err(Failure::Rejected); }
    let rows = data["accounts"].as_array().ok_or(Failure::Invalid)?;
    rows.iter().map(|row| {
        let id = row["id"].as_str().filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())).ok_or(Failure::Invalid)?;
        Ok(Account { cli, id: id.to_owned(), name: row["name"].as_str().unwrap_or(id).to_owned() })
    }).collect()
}

pub(super) fn discover() -> Result<Choices, String> {
    let mut failure = None;
    for cli in [Cli::Cf, Cli::Wrangler] {
        let args: &[&str] = match cli {
            Cli::Cf => &["auth", "whoami", "--json"],
            Cli::Wrangler => &["whoami", "--json"],
        };
        match run(cli, None, args).and_then(|v| accounts(cli, &v)) {
            Ok(mut choices) => {
                return match choices.len() {
                    0 => Err(format!("{} is signed in but has no accounts. Check your account access, then retry.", cli.name())),
                    1 => list(choices.remove(0)),
                    _ => Ok(Choices::Accounts(choices)),
                };
            }
            Err(Failure::Missing) => continue,
            Err(e) => {
                failure.get_or_insert_with(|| match e {
                    Failure::Timeout => format!("{} timed out. Check your connection and try again.", cli.name()),
                    Failure::Invalid => format!("Could not read the {} profile. Update the CLI and try again.", cli.name()),
                    _ => format!("Could not verify your Cloudflare login. Run {} in Terminal, then retry.", cli.login()),
                });
            }
        }
    }
    Err(failure.unwrap_or_else(|| "Cloudflare CLI not found. Install cf or Wrangler, sign in, then retry. Make sure the CLI is on your PATH.".into()))
}

enum Api<'a> { Cf(&'a str), Wrangler(&'a str, String) }

fn system_addresses(netloc: &str) -> std::io::Result<Vec<SocketAddr>> {
    let mut addresses: Vec<_> = netloc.to_socket_addrs()?.collect();
    // ureq tries addresses serially. Two unreachable AAAA records can use
    // up the entire request deadline before the first IPv4 connection.
    addresses.sort_by_key(SocketAddr::is_ipv6);
    Ok(addresses)
}

fn http(timeout: u64) -> ureq::AgentBuilder {
    ureq::AgentBuilder::new().redirects(0).resolver(system_addresses)
        .timeout_connect(Duration::from_secs(timeout.min(4)))
        .timeout(Duration::from_secs(timeout))
}

impl<'a> Api<'a> {
    fn open(cli: Cli, account: &'a str) -> Result<Self, String> {
        match cli {
            Cli::Cf => Ok(Api::Cf(account)),
            Cli::Wrangler => {
                let credentials = run(cli, None, &["auth", "token", "--json"])
                    .map_err(|_| "Update Wrangler and run wrangler login to refresh your credentials.")?;
                let token = credentials["token"].as_str().filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))
                    .ok_or("Use wrangler login or a Cloudflare API token with Tunnel access.")?;
                Ok(Api::Wrangler(account, token.into()))
            }
        }
    }

    fn get(&self, args: &[&str], path: &str, help: &str) -> Result<Value, String> {
        self.request(args, path, None, help)
    }

    fn request(&self, args: &[&str], path: &str, write: Option<(&str, &Value)>, help: &str) -> Result<Value, String> {
        match self {
            Self::Cf(account) => {
                let body;
                let mut args = args.to_vec();
                if let Some((_, value)) = write {
                    body = value.to_string();
                    args.extend(["--body", &body]);
                }
                run(Cli::Cf, Some(account), &args).map_err(|e| match e {
                    Failure::Missing => "Cloudflare CLI not found. Install cf or Wrangler, sign in, then retry.".into(),
                    Failure::Timeout if write.is_none() => "Cloudflare timed out. Check your connection and retry.".into(),
                    _ => help.into(),
                })
            }
            Self::Wrangler(account, token) => {
                let resource = if path.starts_with("zones") { path.into() } else { format!("accounts/{account}/{path}") };
                let request = http(18).build()
                    .request(write.map_or("GET", |w| w.0), &format!("https://api.cloudflare.com/client/v4/{resource}"))
                    .set("Authorization", &format!("Bearer {token}"));
                let response: Value = match write {
                    Some((_, value)) => request.send_json(value),
                    None => request.call(),
                }.map_err(|_| help.to_owned())?.into_json().map_err(|_| help.to_owned())?;
                if response["success"] != true { return Err(help.into()); }
                Ok(response["result"].clone())
            }
        }
    }

    fn config(&self, id: &str) -> Result<Value, String> {
        self.get(&["tunnels", "config", "get", id], &format!("cfd_tunnel/{id}/configurations"),
            "Could not read this tunnel. Check Tunnel Read access and the public hostname in Cloudflare.")
    }

    fn connector(&self, id: &str, binary: &str) -> Result<Command, String> {
        let data = self.get(&["tunnels", "token", "get", id], &format!("cfd_tunnel/{id}/token"),
            "Could not start sharing. Grant Cloudflare Tunnel Write access and retry.")?;
        let token = data.as_str().filter(|s| !s.is_empty()).ok_or("Cloudflare returned no tunnel token. Check Tunnel Write access.")?;
        let mut cmd = command(binary);
        // Remote configuration only. Ignore the user's default local ingress file.
        let config = if cfg!(windows) { "NUL" } else { "/dev/null" };
        cmd.args(["tunnel", "--config", config, "--no-autoupdate", "--grace-period", "1s", "run"])
            .env("TUNNEL_TOKEN", token);
        // The connector can spend 20s trying an unreachable IPv6 edge.
        // UDP connect checks for an IPv4 route without sending a packet.
        if env::var_os("TUNNEL_EDGE_IP_VERSION").is_none()
            && std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("1.1.1.1:443")).is_ok() {
            cmd.env("TUNNEL_EDGE_IP_VERSION", "4");
        }
        Ok(cmd)
    }
}

fn valid_tunnel_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(i, b)| match i {
        8 | 13 | 18 | 23 => b == b'-',
        _ => b.is_ascii_hexdigit(),
    })
}

fn tunnel(row: &Value) -> Option<Tunnel> {
    if !row["deleted_at"].is_null() || (row["config_src"] != "cloudflare" && row["remote_config"] != true) {
        return None;
    }
    let id = row["id"].as_str().filter(|id| valid_tunnel_id(id))?;
    let running = match row["status"].as_str()? {
        "healthy" | "degraded" => true,
        "inactive" | "down" => false,
        _ => return None,
    };
    Some(Tunnel { name: row["name"].as_str()?.into(), id: id.into(), running })
}

pub(super) fn list(account: Account) -> Result<Choices, String> {
    let domains = Api::open(account.cli, &account.id)?.domains(&account.id)?;
    Ok(Choices::Domains(account, domains))
}

fn valid_label(label: &str) -> bool {
    (1..=63).contains(&label.len()) && !label.starts_with('-') && !label.ends_with('-')
        && label.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

fn hostname(host: &str) -> bool {
    host.len() <= 253 && host.contains('.') && host.ends_with(|c: char| c.is_ascii_alphabetic())
        && host.split('.').all(valid_label)
}

fn route(data: &Value) -> Option<Route> {
    let [rule, fallback] = data["config"]["ingress"].as_array()?.as_slice() else { return None };
    if fallback["service"] != "http_status:404" || !fallback["hostname"].is_null()
        || (!rule["path"].is_null() && rule["path"] != "")
        || data["config"]["warp-routing"]["enabled"] == true { return None; }
    let host = rule["hostname"].as_str()?;
    if !hostname(host) { return None; }
    let service = rule["service"].as_str()?.trim_end_matches('/');
    let port = service.strip_prefix("http://127.0.0.1:").or_else(|| service.strip_prefix("http://localhost:"))?.parse::<u16>().ok()?;
    if port < 1024 || matches!(port, 4100 | 4101) { return None; }
    Some(Route { host: host.into(), port })
}

pub(super) struct Prepared {
    pub viewer: sheet_server::share::Viewer,
    pub connector: Option<Command>,
}

pub(super) enum Site {
    Setup(Account, Domain),
    Reuse(Saved),
}

// The three reads are independent. Never run the returned command until both
// ownership/status and the exact loopback route have been checked.
fn resume(saved: &Saved, cli: Cli, binary: &str) -> Result<Option<Command>, String> {
    let api = Api::open(cli, &saved.account)?;
    thread::scope(|scope| {
        let route = scope.spawn(|| api.check_route(saved));
        let command = scope.spawn(|| api.connector(&saved.tunnel, binary));
        let mut tunnel = api.status(&saved.tunnel)?;
        route.join().map_err(|_| "Could not check the sharing route. Try again.")??;
        // The edge can still report the connector we just stopped as healthy.
        // Never launch a second connector alongside an active one.
        if tunnel.running {
            thread::sleep(Duration::from_millis(800));
            tunnel = api.status(&saved.tunnel)?;
            if tunnel.running { return Ok(None); }
        }
        command.join().map_err(|_| "Could not prepare sharing. Try again.")?.map(Some)
    })
}

pub(super) fn prepare(path: &Path, design: &str, site: Site) -> Result<Prepared, String> {
    let host = match &site { Site::Reuse(s) => &s.host, Site::Setup(_, d) => &d.host };
    let binary = env::var("CLOUDFLARED_PATH").unwrap_or_else(|_| "cloudflared".into());
    if matches!(site, Site::Setup(..)) && !command(&binary).arg("--version").status().is_ok_and(|s| s.success()) {
        return Err("Install cloudflared so Sheet can serve this link from your computer. Make sure it is on your PATH and retry.".into());
    }
    let viewer = sheet_server::share::Viewer::start(path, host.clone(), setup::PORT)?;
    let connector = match site {
        Site::Reuse(mut saved) => {
            let command = resume(&saved, saved.cli, &binary).or_else(|first| {
                let other = match saved.cli { Cli::Cf => Cli::Wrangler, Cli::Wrangler => Cli::Cf };
                let command = resume(&saved, other, &binary).map_err(|_| first)?;
                saved.cli = other;
                Ok::<_, String>(command)
            })?;
            saved.save(path, design, false)?;
            command
        }
        Site::Setup(account, domain) => {
            let api = Api::open(account.cli, &account.id)?;
            let t = api.setup(&domain)?;
            Saved { cli: account.cli, account: account.id.clone(), host: domain.host, tunnel: t.id.clone() }
                .save(path, design, true)?;
            if t.running { None } else { Some(api.connector(&t.id, &binary)?) }
        }
    };
    Ok(Prepared { viewer, connector })
}
