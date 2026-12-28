//! Linux change notifications for the local library. A watch is a hint
//! to read the database. SQLite still decides what actually committed.

use std::{
    io,
    mem::MaybeUninit,
    os::unix::{io::OwnedFd, net::UnixStream},
    path::Path,
};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};

/// Match a published selection to its live editor. Linux start ticks are
/// relative to boot, so also distinguish a later boot that reuses the PID.
/// Missing procfs leaves the ordinary time-limited selection in place.
pub(super) fn process_start(pid: i32) -> Option<i64> {
    static BOOT: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    if pid <= 0 { return None; }
    let boot = (*BOOT.get_or_init(|| {
        let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
        Some(u128::from_str_radix(&id.trim().replace('-', ""), 16).ok()? as u64)
    }))?;
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    Some((boot ^ start_ticks(&stat)?) as i64)
}

fn start_ticks(stat: &[u8]) -> Option<u64> {
    // Field 2 (comm) may contain spaces, parentheses and non-UTF8 bytes.
    // The remaining fields start with state (3). Start time is field 22.
    let end = stat.iter().rposition(|&b| b == b')')?;
    let mut fields = std::str::from_utf8(&stat[end + 1..]).ok()?.split_ascii_whitespace();
    if matches!(fields.next()?, "Z" | "X" | "x") { return None; }
    fields.nth(22 - 4)?.parse().ok()
}

#[test]
fn session_requires_a_live_process_and_ignores_the_name() {
    let fields = (4..=24).map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
    assert_eq!(start_ticks(format!("83 (name ) (nested)) S {fields}").as_bytes()), Some(22));
    assert_eq!(start_ticks(format!("83 (gone) Z {fields}").as_bytes()), None);
    assert_eq!(start_ticks(b"83 (short) S 4"), None);
    assert_eq!(process_start(-1), None);
}

/// Remote changes need not generate inotify events. Keep the existing
/// periodic checks on unknown, network and userspace filesystems.
pub fn local(path: &Path) -> bool {
    use linux_raw_sys::general::{BTRFS_SUPER_MAGIC, EXT4_SUPER_MAGIC, TMPFS_MAGIC, XFS_SUPER_MAGIC};
    rustix::fs::statfs(path).is_ok_and(|fs| {
        matches!(
            fs.f_type as u32,
            EXT4_SUPER_MAGIC | BTRFS_SUPER_MAGIC | TMPFS_MAGIC | XFS_SUPER_MAGIC
        )
    })
}

pub struct FileWatch {
    fd: OwnedFd,
    cancel: UnixStream,
}

impl FileWatch {
    pub fn new(path: &Path) -> io::Result<(Self, UnixStream)> {
        let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        inotify::add_watch(
            &fd,
            path,
            WatchFlags::MODIFY | WatchFlags::MOVE_SELF | WatchFlags::DELETE_SELF,
        )?;
        let (cancel, stop) = UnixStream::pair()?;
        Ok((Self { fd, cancel }, stop))
    }

    /// Dropping the other socket interrupts a blocking poll. Losing the
    /// watched inode or events switches the window back to polling.
    pub fn wait(&mut self) -> io::Result<bool> {
        let mut fds = [
            PollFd::new(&self.fd, PollFlags::IN),
            PollFd::new(&self.cancel, PollFlags::IN),
        ];
        loop {
            match poll(&mut fds, None) {
                Err(rustix::io::Errno::INTR) => continue,
                result => {
                    result?;
                    break;
                }
            }
        }
        if !fds[1].revents().is_empty() {
            return Ok(false);
        }
        let mut buffer = [MaybeUninit::uninit(); 4096];
        let mut reader = inotify::Reader::new(&self.fd, &mut buffer);
        loop {
            match reader.next() {
                Ok(event) if event.events() == ReadFlags::MODIFY => {}
                Ok(_) => {
                    return Err(io::Error::other(
                        "The library's write log changed or its watch overflowed.",
                    ));
                }
                Err(rustix::io::Errno::AGAIN) => return Ok(true),
                Err(rustix::io::Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn closing_interrupts_the_watcher_and_a_replaced_wal_requests_polling() {
        for cancel in [true, false] {
            let dir = tempfile::tempdir().expect("dir");
            let path = dir.path().join("store-wal");
            std::fs::write(&path, []).expect("wal");
            let (mut watch, stop) = FileWatch::new(&path).expect("watch");
            let (done, result) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let _ = done.send(watch.wait());
            });
            if cancel {
                drop(stop);
            } else {
                std::fs::rename(&path, dir.path().join("moved")).expect("move");
            }
            let state = result.recv_timeout(Duration::from_secs(3)).expect("watch returned");
            if cancel {
                assert!(!state.expect("cancelled"));
            } else {
                assert!(state.is_err());
            }
            worker.join().expect("thread");
        }
    }
}
