//! One ephemeral profile per request. Never attach to a user's debugging port or reuse cookies.
use super::*;
use std::{
    net::TcpStream,
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};

const MEASURE: &str = include_str!("../../../../../../extensions/browser-capture/capture.js");

struct Browser(Child);
impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn executable() -> Result<PathBuf, ToolError> {
    if let Some(path) = std::env::var_os("SHEET_CHROME") {
        return Ok(path.into());
    }
    let mut paths = Vec::new();
    #[cfg(target_os = "macos")]
    for app in ["Google Chrome", "Chromium", "Brave Browser", "Helium"] {
        paths.push(PathBuf::from(format!(
            "/Applications/{app}.app/Contents/MacOS/{app}"
        )));
    }
    #[cfg(windows)]
    for dir in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
    {
        paths.push(PathBuf::from(dir).join("Google/Chrome/Application/chrome.exe"));
    }
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        for bin in [
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
        ] {
            paths.push(dir.join(bin));
        }
    }
    paths
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| "Install Chrome or set SHEET_CHROME to a Chromium executable.".into())
}

struct Session {
    socket: WebSocket<TcpStream>,
    session: Option<String>,
    id: u32,
    deadline: Instant,
}

impl Session {
    fn receive(&mut self) -> Result<Value, ToolError> {
        loop {
            let left = self
                .deadline
                .checked_duration_since(Instant::now())
                .ok_or("Page timed out. Retry after it loads.")?;
            self.socket.get_ref().set_read_timeout(Some(left))?;
            let message = self.socket.read().map_err(|err| match err {
                tungstenite::Error::Io(ref io)
                    if matches!(
                        io.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    ToolError(
                        "Chrome timed out. Try capturing the loaded tab with the extension.".into(),
                    )
                }
                other => other.into(),
            })?;
            if let Message::Text(text) = message {
                if text.len() > LIMIT {
                    return Err("Page too large. Try a smaller viewport.".into());
                }
                return Ok(serde_json::from_str(&text)?);
            }
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Out {
        self.id += 1;
        let mut msg = json!({"id":self.id,"method":method,"params":params});
        if let Some(session) = &self.session {
            msg["sessionId"] = json!(session);
        }
        self.socket.send(Message::text(msg.to_string()))?;
        loop {
            let mut reply = self.receive()?;
            if reply["id"] == self.id {
                if let Some(error) = reply.get("error") {
                    return Err(format!("Chrome {method}: {error}").into());
                }
                return Ok(reply["result"].take());
            }
        }
    }
}

pub(super) fn capture(args: &Value) -> Result<Snapshot, ToolError> {
    let url = url::Url::parse(str_arg(args, "url")?)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Use an HTTP or HTTPS URL without credentials.".into());
    }
    let width = args["width"].as_u64().unwrap_or(1440).clamp(320, 3840);
    let height = args["height"].as_u64().unwrap_or(900).clamp(200, 3000);
    let full = args["fullPage"].as_bool().unwrap_or(false);
    let profile = tempfile::tempdir()?;
    let mut browser = Browser(
        Command::new(executable()?)
            .args([
                "--headless",
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                // The disposable capture profile has no saved passwords. Do not
                // wait for access to the user's login keychain during navigation.
                #[cfg(target_os = "macos")]
                "--use-mock-keychain",
                "--disable-extensions",
                "--hide-scrollbars",
            ])
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let start = Instant::now();
    let (port, path) = loop {
        if let Ok(contents) = std::fs::read_to_string(profile.path().join("DevToolsActivePort"))
            && let Some((port, path)) = contents.trim().split_once('\n')
        {
            break (port.trim().parse::<u16>()?, path.to_owned());
        }
        if browser.0.try_wait()?.is_some() || start.elapsed() > Duration::from_secs(8) {
            return Err("Chrome did not start. Check SHEET_CHROME.".into());
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    let stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let (socket, _) = tungstenite::client(format!("ws://127.0.0.1:{port}{path}"), stream)?;
    let mut c = Session {
        socket,
        session: None,
        id: 0,
        deadline: start + Duration::from_secs(28),
    };
    let target = c.call("Target.createTarget", json!({"url":"about:blank"}))?;
    let attached = c.call(
        "Target.attachToTarget",
        json!({"targetId":target["targetId"],"flatten":true}),
    )?;
    c.session = Some(str_arg(&attached, "sessionId")?.into());
    c.call(
        "Emulation.setDeviceMetricsOverride",
        json!({"width":width,"height":height,"deviceScaleFactor":1,"mobile":false}),
    )?;
    c.call("Page.enable", json!({}))?;
    c.call("Page.setLifecycleEventsEnabled", json!({"enabled":true}))?;
    let nav = c.call("Page.navigate", json!({"url":url.as_str()}))?;
    if let Some(err) = nav.get("errorText") {
        return Err(format!("Chrome could not load the URL: {err}").into());
    }
    // A site may replace its initial document before DOMContentLoaded. The
    // main frame survives that navigation while the loader id changes.
    loop {
        let event = c.receive()?;
        if event["method"] == "Page.lifecycleEvent"
            && event["params"]["frameId"] == nav["frameId"]
            && event["params"]["name"] == "DOMContentLoaded"
        {
            break;
        }
    }
    let wait = args["waitMs"].as_u64().unwrap_or(800).min(8000);
    std::thread::sleep(Duration::from_millis(wait));
    let world = c.call(
        "Page.createIsolatedWorld",
        json!({"frameId":nav["frameId"]}),
    )?;
    let mut result = c.call(
        "Runtime.evaluate",
        json!({
            "expression":format!("{MEASURE}\nmeasurePage({full})"),
            "contextId":world["executionContextId"], "returnByValue":true, "awaitPromise":true
        }),
    )?;
    if let Some(err) = result.pointer("/exceptionDetails/exception/description") {
        return Err(format!("Page measurement failed: {err}").into());
    }
    let mut snapshot: Snapshot = serde_json::from_value(result["result"]["value"].take())?;
    snapshot.validate()?;
    if snapshot.layers.iter().any(|l| l.raster) {
        let mut pixels = c.call(
            "Page.captureScreenshot",
            json!({"format":"png","captureBeyondViewport":true,
            "clip":{"x":0,"y":0,"width":snapshot.width,"height":snapshot.height,"scale":1}}),
        )?;
        snapshot.png = Some(serde_json::from_value(pixels["data"].take())?);
    }
    Ok(snapshot)
}
