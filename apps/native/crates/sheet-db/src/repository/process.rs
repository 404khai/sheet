//! Only return our own diagnostics. Git, hooks and gh can print private URLs,
//! credentials and arbitrary remote text on either stream.
use super::{DbError, Result, error};
use std::io::Write;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

pub(super) fn failure(output: &Output, fallback: &str) -> DbError {
    let detail = format!("{}\n{}", String::from_utf8_lossy(&output.stderr), String::from_utf8_lossy(&output.stdout)).to_ascii_lowercase();
    let has = |patterns: &[&str]| patterns.iter().any(|s| detail.contains(s));
    error(if has(&["not a git repository", "must be run in a work tree"]) {
        "Choose a local Git checkout. Clone the repository first if needed."
    } else if has(&["not a symbolic ref", "detached head"]) {
        "Git has no branch checked out. Switch to a local branch first."
    } else if has(&["dubious ownership", "unsafe repository"]) {
        "Git refused this repository. Verify its owner and open a trusted checkout."
    } else if has(&["no space left", "disk quota exceeded"]) {
        "The disk is full. Free some space and retry."
    } else if has(&["author identity unknown", "auto-detect email", "empty ident name", "ident name is empty"]) {
        "Set your Git user.name and user.email in this repository before committing."
    } else if has(&["failed to sign", "gpg failed", "signing failed"]) {
        "Git could not sign the commit. Check your signing key and try again."
    } else if has(&[
        "could not resolve",
        "couldn't resolve",
        "no such host",
        "network is unreachable",
        "network is down",
        "connection refused",
        "connection reset",
        "failed to connect",
        "timed out",
        "timeout",
        "no route to host",
        "unexpected disconnect",
        "error connecting",
        "unable to access the internet",
    ]) {
        "Could not reach the remote. Check your connection. Verify any pending push or PR before retrying. Local work is safe."
    } else if has(&["certificate", "host key verification failed", "host identification has changed", "tls handshake"]) {
        "Could not verify the remote server. Check its address and trusted keys before retrying."
    } else if has(&["non-fast-forward", "fetch first", "stale info"]) {
        "The remote branch has other commits. Fetch and reconcile them in Git, then review the branch again."
    } else if has(&["gh006", "gh013", "protected branch", "repository rule", "pre-receive hook declined"]) {
        "The server rejected this push. Check branch rules or use a feature branch. Your commit is still local."
    } else if has(&["already exists for", "pull request already exists"]) {
        "A pull request already exists for this branch. Open it on GitHub."
    } else if has(&["no commits between"]) {
        "There are no new commits for this pull request. Verify the base and head branches."
    } else if has(&["gh auth login"]) {
        "Sign in to GitHub with gh auth login, then refresh repositories."
    } else if has(&["rate limit", "http 429"]) {
        "GitHub’s rate limit was reached. Wait before trying again."
    } else if has(&[
        "authentication failed",
        "could not read username",
        "terminal prompts disabled",
        "bad credentials",
        "http 401",
        "permission denied (publickey",
        "invalid username or token",
    ]) {
        "Authentication failed. Sign in to the Git host or check your SSH key and retry."
    } else if has(&["repository not found", "does not appear to be a git repository", "could not read from remote repository", "http 404"]) {
        "The remote repository is missing or inaccessible. Check its address and your access."
    } else if has(&[
        "http 403",
        "returned error: 403",
        "write access",
        "permission to ",
        "not permitted",
        "permission denied",
        "read-only",
        "forbidden",
        "access denied",
    ]) {
        "Access denied. Check your account and write permissions for this repository and branch. Local work is safe."
    } else if has(&["http 422", "validation failed"]) {
        "GitHub rejected this pull request. Check the base branch, changes and existing pull requests."
    } else {
        fallback
    })
}

// Stop the transport as well as its parent. A stalled SSH/credential helper
// must not keep an MCP worker waiting or continue a push after a timeout.
fn stop(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        use rustix::process::{Pid, Signal, kill_process_group};
        let _ = kill_process_group(Pid::from_child(child), Signal::KILL);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill").creation_flags(0x08000000).args(["/T", "/F", "/PID", &child.id().to_string()]).output();
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub(super) fn network(cmd: &mut Command, input: Option<Vec<u8>>, fallback: &str) -> Result<Vec<u8>> {
    let result = run(cmd, input, Duration::from_secs(60)).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound if is_gh(cmd) => error("Could not start GitHub CLI. Install gh and sign in to GitHub first."),
        std::io::ErrorKind::TimedOut => error("The request timed out. Check your connection and verify any pending push or PR before retrying."),
        _ => error(fallback),
    })?;
    if !result.status.success() {
        return Err(failure(&result, fallback));
    }
    Ok(result.stdout)
}

fn is_gh(cmd: &Command) -> bool {
    std::path::Path::new(cmd.get_program()).file_stem().is_some_and(|name| name == "gh")
}

fn run(cmd: &mut Command, input: Option<Vec<u8>>, timeout: Duration) -> std::io::Result<Output> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let deadline = std::time::Instant::now() + timeout;
    // Drain both pipes while writing a potentially large PR body. Do not
    // hold unbounded server output in memory or wait on inherited pipes.
    let (done, complete) = mpsc::channel::<()>();
    let spawn = |mut stream: Box<dyn std::io::Read + Send>| {
        let done = done.clone();
        std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
            use std::io::Read;
            let mut data = Vec::new();
            let read = stream.by_ref().take(1024 * 1024).read_to_end(&mut data).and_then(|_| std::io::copy(&mut stream, &mut std::io::sink()));
            drop(done);
            read.map(|_| data)
        })
    };
    let stdout = spawn(Box::new(child.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?));
    let stderr = spawn(Box::new(child.stderr.take().ok_or(std::io::ErrorKind::BrokenPipe)?));
    let stdin = child.stdin.take();
    let written = std::thread::spawn(move || {
        let _done = done;
        if let (Some(mut pipe), Some(bytes)) = (stdin, input) {
            pipe.write_all(&bytes)?;
        }
        Ok::<_, std::io::Error>(())
    });
    if complete.recv_timeout(timeout) == Err(mpsc::RecvTimeoutError::Timeout) {
        stop(&mut child);
        return Err(std::io::ErrorKind::TimedOut.into());
    }
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            stop(&mut child);
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout = stdout.join().map_err(|_| std::io::ErrorKind::Other)??;
    let stderr = stderr.join().map_err(|_| std::io::ErrorKind::Other)??;
    if status.success() {
        written.join().map_err(|_| std::io::ErrorKind::Other)??;
    }
    Ok(Output { status, stdout, stderr })
}

#[cfg(all(test, unix))]
#[test]
fn stalled_transport_is_stopped_even_with_an_open_helper_pipe() {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "sleep 12 & wait"]);
    let start = std::time::Instant::now();
    let error = run(&mut cmd, None, Duration::from_millis(100)).expect_err("timeout");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[cfg(all(test, unix))]
#[test]
fn remote_failures_are_actionable_and_never_echo_private_output() {
    for (message, expected) in [
        ("Could not resolve host", "connection"),
        ("ssh: connect to host: connection timed out", "connection"),
        ("Permission denied (publickey)", "SSH key"),
        ("HTTP 403", "Access denied"),
        ("Host key verification failed", "trusted keys"),
        ("GH013: Repository rule violations", "branch rules"),
        ("HTTP 429", "rate limit"),
        ("a pull request already exists for this branch", "already exists"),
        ("unknown error", "Check GitHub"),
    ] {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", r#"echo "$1: https://PRIVATE@example.test" >&2; exit 1"#, "gh", message]);
        let error = network(&mut cmd, None, "Check GitHub").expect_err("failed").to_string();
        assert!(error.contains(expected) && !error.contains("PRIVATE"), "{error}");
    }
}
