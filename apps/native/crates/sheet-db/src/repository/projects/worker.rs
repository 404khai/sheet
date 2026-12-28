//! Poll file stamps to survive branch switches, replaced folders and network
//! disks. On supported local disks inotify or FSEvents can skip idle walks.
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{FOLDER, Scope};
use crate::Db;

/// Lets a burst of edits, or a tool saving several files, settle into one pass.
const SETTLE: Duration = Duration::from_millis(200);
const ACTIVE: Duration = Duration::from_millis(400);
const IDLE: Duration = Duration::from_millis(1000);

/// Keeps project files and the library in sync until dropped.
pub struct SyncWorker {
    stop: Arc<AtomicBool>,
}

impl Drop for SyncWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// A sorted directory at a time bounds scratch space by fan-out instead
/// of the total number of files (a project can have 100,000 frame files).
fn stamp(roots: &[PathBuf], mut watch: impl FnMut(&Path)) -> u64 {
    fn visit(dir: &Path, depth: u8, hash: &mut DefaultHasher, watch: &mut impl FnMut(&Path)) {
        watch(dir);
        // Identical trees under different roots are different projects, and a
        // folder can move between two open roots.
        dir.hash(hash);
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut files = Vec::new();
        for entry in entries.flatten() {
            // Not Path::metadata: don't follow links out of the project.
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() && depth > 0 {
                files.push((entry.file_name(), true, 0, None));
            } else if meta.is_file() {
                files.push((entry.file_name(), false, meta.len(), meta.modified().ok()));
            }
        }
        files.sort_unstable();
        files.hash(hash);
        for (name, is_dir, ..) in files {
            if is_dir { visit(&dir.join(name), depth - 1, hash, watch); }
        }
    }
    let mut hash = DefaultHasher::new();
    roots.hash(&mut hash);
    for root in roots {
        visit(&root.join(FOLDER), 2, &mut hash, &mut watch);
    }
    hash.finish()
}

#[cfg(target_os = "linux")]
mod local {
    use super::*;
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags as Flags};
    use std::os::fd::OwnedFd;

    /// A quiet local tree can reuse its last stamp. Any event (including
    /// queue overflow, lost watches or a move) forces another complete walk.
    /// Periodic reconciliation also covers changes such as mmap writes.
    pub(super) struct Tree {
        roots: Vec<PathBuf>,
        fd: OwnedFd,
        checked: Instant,
        stamp: u64,
    }

    impl Tree {
        fn quiet(&self, roots: &[PathBuf]) -> bool {
            self.roots == roots && self.checked.elapsed() < Duration::from_secs(60)
                && matches!(rustix::io::read(&self.fd, &mut [0u8; 4096]), Err(rustix::io::Errno::AGAIN))
        }
    }

    pub(super) fn observe(roots: &[PathBuf], tree: &mut Option<Tree>) -> u64 {
        if let Some(tree) = tree.as_ref().filter(|t| t.quiet(roots)) { return tree.stamp; }
        // Arm before reading each directory. A concurrent change queues
        // another walk, including one between this scan and the settle check.
        *tree = None;
        let mut handle = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).ok();
        let base = Flags::ONLYDIR | Flags::DONT_FOLLOW | Flags::MOVE_SELF | Flags::DELETE_SELF;
        let files = base | Flags::MODIFY | Flags::CLOSE_WRITE | Flags::MOVE | Flags::CREATE | Flags::DELETE | Flags::ATTRIB;
        let mut add = |path: &Path, flags| {
            if let Some(fd) = &handle
                && (!crate::watch::local(path) || inotify::add_watch(fd, path, flags).is_err())
            {
                // Missing folder, network mount, watch limit or permissions.
                // Keep polling with the same cadence as other platforms.
                handle = None;
            }
        };
        for root in roots { add(root, base); }
        let value = stamp(roots, |dir| add(dir, files));
        *tree = handle.map(|fd| Tree { roots: roots.to_vec(), fd, checked: Instant::now(), stamp: value });
        value
    }
}

#[cfg(target_os = "macos")]
mod local {
    use super::*;
    use sheet_appkit::DirectoryWatch;

    pub(super) struct Tree {
        roots: Vec<PathBuf>,
        watch: DirectoryWatch,
        checked: Instant,
        stamp: u64,
    }

    pub(super) fn observe(roots: &[PathBuf], tree: &mut Option<Tree>, settle: bool) -> u64 {
        let mut current = tree.take().filter(|t| t.roots == roots);
        let changed = current.as_ref().and_then(|t| t.watch.take_changes());
        // Events can be coalesced or arrive after the settle interval.
        // Always confirm an external update with a fresh second walk.
        if !settle && changed == Some(false)
            && let Some(t) = &current && t.checked.elapsed() < Duration::from_secs(60)
        {
            let value = t.stamp;
            *tree = current;
            return value;
        }
        if changed.is_none() {
            current = None;
            if let Some(watch) = DirectoryWatch::new(roots.iter().map(|root| root.join(FOLDER))) {
                current = Some(Tree { roots: roots.to_vec(), watch, checked: Instant::now(), stamp: 0 });
            }
        }
        // A nested volume may not have the same coverage as its parent.
        let value = stamp(roots, |dir| {
            if current.is_some() && !DirectoryWatch::local(dir) { current = None; }
        });
        if let Some(t) = &mut current {
            t.stamp = value;
            t.checked = Instant::now();
        }
        *tree = current;
        value
    }
}

impl SyncWorker {
    pub fn start(path: &Path) -> Result<Self, crate::DbError> {
        let db = Db::open_worker(path)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name("sheet-projects".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || run(&db, &stopped))
            .map_err(super::error)?;
        Ok(Self { stop })
    }
}

fn run(db: &Db, stop: &AtomicBool) {
    #[cfg(target_os = "macos")]
    sheet_appkit::set_worker_qos(false);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let mut tree = None;
    let mut synced = None;
    let mut version = None;
    let mut busy_until = Instant::now();
    while !stop.load(Ordering::Acquire) {
        let generation = db.edit_generation();
        let roots: Vec<_> = db.projects().unwrap_or_default().into_iter().map(|p| p.root).collect();
        let mut again = false;
        if roots.is_empty() {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            drop(tree.take());
            synced = None;
            version = None;
        } else {
            #[cfg(target_os = "linux")]
            let mut observe = |roots: &[PathBuf], _| local::observe(roots, &mut tree);
            #[cfg(target_os = "macos")]
            let mut observe = |roots: &[PathBuf], settle| local::observe(roots, &mut tree, settle);
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            let observe = |roots: &[PathBuf], _| stamp(roots, |_| {});
            let seen = observe(&roots, false);
            let edits = (generation, db.data_version());
            let scope = if synced != Some(seen) { Some(Scope::Everything) } else { (version != Some(edits)).then_some(Scope::Edits) };
            if let Some(scope) = scope {
                std::thread::sleep(SETTLE);
                if scope == Scope::Everything && observe(&roots, true) != seen {
                    continue;
                }
                match db.sync_projects(scope) {
                    Ok(retry) => again = retry,
                    Err(e) => {
                        if !e.is_busy() {
                            eprintln!("Sheet could not sync project files ({e}). Retrying.");
                        }
                        again = true;
                    }
                }
                busy_until = Instant::now() + Duration::from_secs(30);
                // Our own writes move the stamp too; one extra scan confirms them.
                synced = (!again && scope == Scope::Everything).then_some(seen).or(if scope == Scope::Edits { synced } else { None });
                version = (!again).then_some(edits);
            }
        }
        let wait = if again || Instant::now() < busy_until { ACTIVE } else { IDLE };
        db.wait_for_edit(generation, wait);
    }
}

#[cfg(test)]
#[test]
fn moving_designs_between_open_roots_changes_the_stamp() {
    let dir = tempfile::tempdir().expect("projects");
    let roots = vec![dir.path().join("a"), dir.path().join("b")];
    fs::create_dir_all(roots[0].join(FOLDER).join("board/frames")).expect("design");
    fs::create_dir_all(&roots[1]).expect("empty project");
    fs::write(roots[0].join(FOLDER).join("board/frames/a.json"), b"frame").expect("frame");
    let before = stamp(&roots, |_| {});
    assert_eq!(stamp(&roots, |_| {}), before);
    fs::rename(roots[0].join(FOLDER), roots[1].join(FOLDER)).expect("move");
    assert_ne!(stamp(&roots, |_| {}), before);
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn recursive_events_and_settle_walk_cover_atomic_replacements() {
    let dir = tempfile::tempdir().expect("project");
    let roots = vec![dir.path().canonicalize().expect("root")];
    let designs = roots[0].join(FOLDER);
    let frames = designs.join("board/frames");
    fs::create_dir_all(&frames).expect("frames");
    let file = frames.join("a.json");
    fs::write(&file, b"old").expect("initial");
    let mut tree = None;
    let before = local::observe(&roots, &mut tree, false);
    assert_eq!(local::observe(&roots, &mut tree, false), before);
    fs::write(frames.join("new"), b"new contents").expect("replacement");
    fs::rename(frames.join("new"), &file).expect("install");
    let start = Instant::now();
    let changed = loop {
        let value = local::observe(&roots, &mut tree, false);
        if value != before { break value; }
        assert!(start.elapsed() < Duration::from_secs(5), "missed a nested replacement");
        std::thread::sleep(Duration::from_millis(20));
    };
    fs::write(&file, b"another edit during settle").expect("simultaneous edit");
    assert_ne!(local::observe(&roots, &mut tree, true), changed);
    fs::rename(&designs, roots[0].join("old")).expect("move tree");
    fs::create_dir(&designs).expect("replace root");
    assert_eq!(local::observe(&roots, &mut tree, false), stamp(&roots, |_| {}));
    fs::remove_dir(&designs).expect("remove root");
    local::observe(&roots, &mut tree, false);
    assert!(tree.is_none(), "keep polling a missing folder");
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn a_quiet_tree_notices_replaced_frames_moved_folders_and_new_roots() {
    let dir = tempfile::tempdir().expect("project");
    let roots = vec![dir.path().to_owned()];
    let frames = dir.path().join(FOLDER).join("board/frames");
    fs::create_dir_all(&frames).expect("frames");
    let file = frames.join("a.json");
    fs::write(&file, b"old").expect("initial");
    let mut tree = None;
    let before = local::observe(&roots, &mut tree);
    assert_eq!(local::observe(&roots, &mut tree), before);
    let next = frames.join("new");
    fs::write(&next, b"new contents").expect("replacement");
    fs::rename(&next, &file).expect("install");
    let changed = local::observe(&roots, &mut tree);
    assert_ne!(before, changed);
    fs::rename(frames.parent().expect("board"), dir.path().join(FOLDER).join("renamed")).expect("move");
    let moved = local::observe(&roots, &mut tree);
    assert_ne!(changed, moved);
    let missing = vec![dir.path().join("another")];
    let absent = local::observe(&missing, &mut tree);
    assert!(tree.is_none(), "a missing root still needs the polling fallback");
    fs::create_dir_all(missing[0].join(FOLDER).join("board")).expect("new folder");
    assert_ne!(local::observe(&missing, &mut tree), absent);
}
