//! One recursive FSEvents stream for a set of local project folders. Never
//! put paths in an unbounded queue. The database worker reads the files.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use notify::{Config, PathOp, RecommendedWatcher, Watcher};

const QUIET: u8 = 0;
const DIRTY: u8 = 1;
const LOST: u8 = 2;

pub struct DirectoryWatch {
    _watcher: RecommendedWatcher,
    state: Arc<AtomicU8>,
    roots: Vec<(PathBuf, (u64, u64))>,
}

fn identity(path: &Path) -> Option<(u64, u64)> {
    let metadata = path.symlink_metadata().ok()?;
    metadata.is_dir().then(|| (metadata.dev(), metadata.ino()))
}

impl DirectoryWatch {
    pub fn local(path: &Path) -> bool {
        let Ok(path) = CString::new(path.as_os_str().as_bytes()) else { return false };
        let mut info = std::mem::MaybeUninit::uninit();
        // SAFETY: path is a NUL-terminated name. statfs initializes the
        // entire output structure on success. Never read a failed result.
        let info = unsafe {
            if libc::statfs(path.as_ptr(), info.as_mut_ptr()) != 0 { return false; }
            info.assume_init()
        };
        let kind = info.f_fstypename.map(|c| c as u8);
        info.f_flags & libc::MNT_LOCAL as u32 != 0 && (kind.starts_with(b"apfs\0") || kind.starts_with(b"hfs\0"))
    }

    pub fn new(paths: impl Iterator<Item = PathBuf>) -> Option<Self> {
        let roots: Vec<_> = paths.map(|path| {
            if !Self::local(&path) { return None; }
            let id = identity(&path)?;
            Some((path, id))
        }).collect::<Option<_>>()?;
        if roots.is_empty() { return None; }
        let state = Arc::new(AtomicU8::new(QUIET));
        let signal = state.clone();
        let config = Config::default().with_fsevent_latency(Duration::from_millis(50));
        let mut watcher = RecommendedWatcher::new(move |result: notify::Result<notify::Event>| {
            let status = match result {
                Ok(event) if !event.need_rescan() && event.info() != Some("mount") => DIRTY,
                _ => LOST,
            };
            signal.fetch_max(status, Ordering::Release);
        }, config).ok()?;
        watcher.update_paths(roots.iter().map(|(path, _)| PathOp::watch_recursive(path)).collect()).ok()?;
        Some(Self { _watcher: watcher, state, roots })
    }

    /// None means coverage was lost. A renamed or replaced root can have
    /// the same name while the stream follows its old inode.
    pub fn take_changes(&self) -> Option<bool> {
        if self.roots.iter().any(|(path, expected)| identity(path) != Some(*expected)) { return None; }
        match self.state.swap(QUIET, Ordering::AcqRel) {
            QUIET => Some(false),
            DIRTY => Some(true),
            _ => None,
        }
    }
}
