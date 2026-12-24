//! A connector belongs to one local viewer. Cloudflare may still report its
//! connections for a minute after the child exits, even on a clean shutdown.
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;
use rune::time::Instant;
use serde_json::Value;

static EXITED: Mutex<Vec<(Instant, String)>> = Mutex::new(Vec::new());
const KEEP: Duration = Duration::from_secs(90);

fn all_exited(connections: &Value, exited: &[(Instant, String)]) -> bool {
    connections.as_array().is_some_and(|rows| !rows.is_empty() && rows.iter().all(|row| {
        row["client_id"].as_str().is_some_and(|id| {
            exited.iter().any(|(when, local)| local == id && when.elapsed() < KEEP)
        })
    }))
}

pub(super) fn stopped_here(connections: &Value) -> bool {
    all_exited(connections, &EXITED.lock().unwrap_or_else(|e| e.into_inner()))
}

pub(in crate::sharing) struct Connector {
    child: Option<Child>,
    reader: Option<thread::JoinHandle<Option<String>>>,
}

impl Connector {
    pub fn launch(mut command: Command) -> Result<Self, String> {
        let mut child = command.stderr(Stdio::piped()).spawn()
            .map_err(|_| "Could not start cloudflared. Install it on your PATH and retry.")?;
        // Retain only the generated instance UUID. Unknown output formats
        // disable the quick restart optimization. Never log tunnel output.
        let reader = child.stderr.take().map(|pipe| thread::spawn(move || {
            let mut id = None;
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if let Some((_, value)) = line.split_once("Generated Connector ID: ")
                    && super::valid_tunnel_id(value.trim()) {
                    id = Some(value.trim().to_owned());
                }
            }
            id
        }));
        Ok(Self { child: Some(child), reader })
    }

    pub fn running(&mut self) -> bool { self.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) }
}

impl Drop for Connector {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else { return };
        let reader = self.reader.take();
        // Signal before leaving Drop, even when the app itself is quitting.
        #[cfg(unix)]
        let stopping = {
            use rustix::process::{Pid, Signal, kill_process};
            matches!(child.try_wait(), Ok(None))
                && i32::try_from(child.id()).ok().and_then(Pid::from_raw)
                    .is_some_and(|pid| kill_process(pid, Signal::TERM).is_ok())
        };
        #[cfg(not(unix))]
        let stopping = false;
        if !stopping { let _ = child.kill(); }
        thread::spawn(move || {
            if stopping {
                for _ in 0..40 {
                    if matches!(child.try_wait(), Ok(Some(_))) { break; }
                    thread::sleep(Duration::from_millis(50));
                }
                let _ = child.kill();
            }
            if child.wait().is_ok() && let Some(id) = reader.and_then(|r| r.join().ok()).flatten() {
                let mut exited = EXITED.lock().unwrap_or_else(|e| e.into_inner());
                exited.retain(|(when, _)| when.elapsed() < KEEP);
                exited.push((Instant::now(), id));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_recently_exited_local_connectors_can_be_ignored() {
        let exited = [(Instant::now(), "local".into())];
        let own = json!([{"client_id":"local"}, {"client_id":"local"}]);
        assert!(all_exited(&own, &exited));
        assert!(!all_exited(&own, &[(Instant::now() - KEEP, "local".into())]));
        for unknown in [json!([]), json!([{}]), json!([{"client_id":"local"}, {"client_id":"other"}])] {
            assert!(!all_exited(&unknown, &exited));
        }
    }
}
