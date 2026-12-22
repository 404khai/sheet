//! Loopback links an agent can give the person: a hand-off bundle or a browser preview.
//! Both open only on this computer; neither publishes anything.

use std::io::{BufRead, BufReader, Write};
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
    check_served(ctx, addr, &url)?;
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
    let (document, revision) = load(ctx.db, design, draft)?;
    if !crate::play::is_frame(&document, root) {
        return Err(ToolError(format!("`rootId` must be a top-level frame, and \"{root}\" is not one. Use getTreeSummary to find frame ids. No link was made.")));
    }
    let addr = address(ctx)?;
    let expires = sheet_db::now_ms() + crate::play::TTL * 1000;
    let mut url = crate::play::url(addr, data_dir(ctx)?, design, draft, root)?;
    check_served(ctx, addr, &url)?;
    if compare {
        url.push_str("/compare");
    }
    if let Some(device) = device {
        url.push_str("?device=");
        url.push_str(device.key());
    }
    Ok(json!({ "url": url, "expiresAt": iso(expires), "revision": revision, "localOnly": true }))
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
/// same library accepts it. Asking it is the only way to know.
fn check_served(ctx: &Ctx<'_>, addr: SocketAddr, url: &str) -> Result<(), ToolError> {
    if ctx.addr.is_some() {
        return Ok(());
    }
    let path = url.find("/api/").map_or("", |at| &url[at..]);
    let status = || -> std::io::Result<String> {
        let mut stream = TcpStream::connect_timeout(&addr, PROBE_TIMEOUT)?;
        stream.set_read_timeout(Some(PROBE_TIMEOUT))?;
        stream.set_write_timeout(Some(PROBE_TIMEOUT))?;
        write!(stream, "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")?;
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line)?;
        Ok(line)
    };
    if status().is_ok_and(|line| line.split_whitespace().nth(1) == Some("200")) {
        return Ok(());
    }
    Err(ToolError(format!(
        "No Sheet server on {addr} can open this library's links. Open {} on the same library, then retry.",
        crate::APP_NAME
    )))
}

#[cfg(test)]
mod tests;
