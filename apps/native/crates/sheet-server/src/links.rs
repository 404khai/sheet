//! Loopback links an agent can give the person: a hand-off bundle or a browser preview.
//! Both open only on this computer; neither publishes anything.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use serde_json::{Value, json};
use sheet_model::interactions::PreviewDevice;

use crate::tools::{Ctx, Out, ToolError, iso, load, opt_str, str_arg};

/// A hand-off is built before its status line, which takes a while for a large design.
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

pub(crate) fn handoff(ctx: &Ctx<'_>, args: &Value) -> Out {
    let design = str_arg(args, "designId")?;
    let draft = opt_str(args, "draftId");
    let (_, revision) = load(ctx.db, design, draft)?;
    let addr = address(ctx)?;
    let secret = crate::handoff::secret(data_dir(ctx)?)?;
    let (token, expires) = crate::handoff::create(&secret, design, draft)?;
    let url = format!("http://{addr}/api/handoff/{token}");
    check_served(ctx, addr, &secret, &url)?;
    Ok(json!({ "url": url, "expiresAt": iso(expires), "revision": revision, "localOnly": true }))
}

pub(crate) fn play(ctx: &Ctx<'_>, args: &Value) -> Out {
    let design = str_arg(args, "designId")?;
    let draft = opt_str(args, "draftId");
    let root = str_arg(args, "rootId")?;
    let device = match opt_str(args, "device") {
        None => None,
        Some(key) => Some(
            PreviewDevice::OPTIONS
                .into_iter()
                .find(|device| device.key() == key)
                .ok_or_else(|| ToolError(format!("`device` must be frame, phone, tablet or desktop, not \"{key}\". No link was made.")))?,
        ),
    };
    let compare = match args.get("compare") {
        None => false,
        Some(value) => value.as_bool().ok_or_else(|| ToolError("Pass `compare` as true or false. No link was made.".into()))?,
    };
    load(ctx.db, design, draft)?;
    // The preview refuses archived designs and finished branches, so no link to one.
    let (revision, document) = ctx.db.live_document(design, draft).map_err(|_| {
        ToolError("This design is archived, or the branch is applied or closed, so it has no preview. Restore or reopen it first. No link was made.".into())
    })?;
    if !crate::play::is_frame(&document, root) {
        return Err(ToolError(format!("`rootId` must be a top-level frame, and \"{root}\" is not one. Use getTreeSummary to find frame ids. No link was made.")));
    }
    let addr = address(ctx)?;
    let expires = sheet_db::now_ms() / 1000 + crate::play::TTL;
    let dir = data_dir(ctx)?;
    let mut url = crate::play::url_until(addr, dir, design, draft, root, expires)?;
    check_served(ctx, addr, &crate::handoff::secret(dir)?, &url)?;
    if compare {
        url.push_str("/compare");
    }
    if let Some(device) = device {
        url.push_str("?device=");
        url.push_str(device.key());
    }
    Ok(json!({ "url": url, "expiresAt": iso(expires * 1000), "revision": revision, "localOnly": true }))
}

fn data_dir<'a>(ctx: &'a Ctx<'_>) -> Result<&'a std::path::Path, ToolError> {
    ctx.db
        .file()
        .and_then(|file| std::path::Path::new(file).parent())
        .ok_or_else(|| ToolError("Links need a design library saved to a file. Set SHEET_SQLITE_PATH to one and retry.".into()))
}

/// The server this process runs, or for stdio the one Sheet is expected to be running.
fn address(ctx: &Ctx<'_>) -> Result<SocketAddr, ToolError> {
    let addr = match ctx.addr {
        Some(addr) => addr,
        None => {
            let configured = std::env::var("SHEET_MCP_ADDR").unwrap_or_else(|_| crate::DEFAULT_ADDR.into());
            configured
                .to_socket_addrs()
                .ok()
                .and_then(|mut found| found.next())
                .ok_or_else(|| ToolError(format!("SHEET_MCP_ADDR is not an address: \"{configured}\". Use 127.0.0.1:<port>.")))?
        }
    };
    if !addr.ip().is_loopback() {
        return Err(ToolError("Links need Sheet's loopback server. Use 127.0.0.1 for SHEET_MCP_ADDR.".into()));
    }
    Ok(addr)
}

/// A stdio process serves no HTTP, so the link only works if another Sheet server with the
/// same library accepts it. A link is a credential: it is sent only after the listener has
/// proved it holds the signing key.
fn check_served(ctx: &Ctx<'_>, addr: SocketAddr, secret: &str, url: &str) -> Result<(), ToolError> {
    if ctx.addr.is_some() {
        return Ok(());
    }
    let refused = || {
        ToolError(format!(
            "No Sheet server on {addr} can open this library's links. Open an up to date {} on the same library, then retry.",
            crate::APP_NAME
        ))
    };
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes)?;
    let challenge = sheet_db::b64::encode_url(&bytes);
    let proof = crate::handoff::proof(secret, &challenge).ok_or_else(refused)?;
    let ready = get(addr, &format!("/ready?challenge={challenge}")).map_err(|_| refused())?;
    if !ready.contains(&proof) {
        return Err(refused());
    }
    // Two libraries can share a configured secret, so also ask for the link itself.
    let path = url.find("/api/").map_or("", |at| &url[at..]);
    let served = get(addr, path).map_err(|_| refused())?;
    if served.split_whitespace().nth(1) != Some("200") {
        return Err(refused());
    }
    Ok(())
}

/// The start of the response to a GET: enough for the status line and a readiness proof.
fn get(addr: SocketAddr, path: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect_timeout(&addr, PROBE_TIMEOUT)?;
    stream.set_read_timeout(Some(PROBE_TIMEOUT))?;
    stream.set_write_timeout(Some(PROBE_TIMEOUT))?;
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")?;
    let mut head = Vec::new();
    stream.take(4096).read_to_end(&mut head)?;
    Ok(String::from_utf8_lossy(&head).into_owned())
}

#[cfg(test)]
mod tests;
