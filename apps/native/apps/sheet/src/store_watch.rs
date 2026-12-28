use std::io;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use sheet_db::Db;
#[cfg(target_os = "macos")]
use sheet_appkit::FileWatch;
#[cfg(target_os = "linux")]
use sheet_db::watch::FileWatch;

pub(crate) fn supported(_db: &Db) -> bool {
    #[cfg(target_os = "macos")]
    { Db::editor_session_start().is_some() }
    #[cfg(target_os = "linux")]
    { _db.database_path().is_some_and(sheet_db::watch::local) }
}

const QUIET: u8 = 0;
const CHANGED: u8 = 1;
const FAILED: u8 = 2;

fn wal_path(path: &Path) -> PathBuf {
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    wal.into()
}

#[derive(Default)]
pub(crate) struct ExistingReaders {
    #[cfg(target_os = "macos")]
    processes: Vec<(i32, i64)>,
    #[cfg(target_os = "linux")]
    possible: bool,
    next_check: f64,
}

impl ExistingReaders {
    #[cfg(target_os = "linux")]
    pub fn detect(path: &Path) -> Self {
        // Check before SQLite opens this window. A pre-existing WAL may
        // belong to an older MCP server that still expires focus after 30s.
        // Err on the side of renewing, without enumerating other processes.
        let possible = wal_path(path).try_exists().unwrap_or(true) || Db::editor_session_start().is_none();
        Self { possible, next_check: 0. }
    }

    #[cfg(target_os = "macos")]
    pub fn detect(path: &Path) -> Self {
        if !wal_path(path).is_file() || Db::editor_session_start().is_none() {
            return Self::default();
        }
        let processes = sheet_appkit::existing_sheet_readers(path).unwrap_or_else(|error| {
            eprintln!("Sheet could not check for existing MCP readers ({error}). Restart older servers after updating.");
            Vec::new()
        });
        Self { processes, next_check: 0. }
    }

    pub fn poll(&mut self, db: &Db, clock: f64, tx: &mut rune::Tx) {
        #[cfg(target_os = "linux")]
        if !self.possible { return; }
        #[cfg(target_os = "macos")]
        if self.processes.is_empty() { return; }
        if clock >= self.next_check {
            #[cfg(target_os = "macos")]
            {
                self.processes.retain(|&(pid, started)| sheet_appkit::process_start(pid) == Some(started));
                if self.processes.is_empty() { return; }
            }
            self.next_check = clock + if db.renew_editor_focus().is_ok() { 10. } else { 0.1 };
        }
        tx.wake_at(self.next_check);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn an_older_reader_keeps_the_compatibility_wake() {
    let dir = tempfile::tempdir().expect("library");
    let path = dir.path().join("sheet.db");
    let mut first = ExistingReaders::detect(&path);
    let db = Db::open(&path).expect("first window");
    let mut tx = rune::Tx::default();
    first.poll(&db, 0., &mut tx);
    assert_eq!(tx.wakes.is_empty(), Db::editor_session_start().is_some());
    let mut tx = rune::Tx::default();
    ExistingReaders::detect(&path).poll(&db, 0., &mut tx);
    assert_eq!(tx.wakes, [Duration::from_secs(10)]);
}

pub(crate) struct StoreWatch {
    _cancel: UnixStream,
    state: Arc<AtomicU8>,
}

impl StoreWatch {
    pub fn start(db: &Db, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        let path = db.database_path().ok_or_else(|| io::Error::other("No database file."))?.to_owned();
        let (mut watch, cancel) = FileWatch::new(&wal_path(&path))?;
        let state = Arc::new(AtomicU8::new(CHANGED));
        let signal = state.clone();
        std::thread::Builder::new().name("sheet-store-watch".into()).spawn(move || {
            sheet_render::workers::background_thread();
            let notify = || {
                if signal.swap(CHANGED, Ordering::AcqRel) == QUIET {
                    wake();
                }
            };
            let mut run = || -> io::Result<()> {
                let reader = Db::open_worker(&path).map_err(io::Error::other)?;
                while watch.wait()? {
                    std::thread::sleep(Duration::from_millis(16));
                    let mut observed = None;
                    while let Err(error) = reader.try_writer_barrier() {
                        if !error.is_busy() {
                            return Err(io::Error::other(error));
                        }
                        if Arc::strong_count(&signal) == 1 {
                            return Ok(());
                        }
                        let version = reader.data_version();
                        if observed != Some(version) {
                            observed = Some(version);
                            notify();
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    notify();
                }
                Ok(())
            };
            if let Err(error) = run() {
                eprintln!("Sheet lost the database watch ({error}); checking periodically instead.");
                signal.store(FAILED, Ordering::Release);
                wake();
            }
        })?;
        Ok(Self { _cancel: cancel, state })
    }

    pub fn changed(&self) -> Option<bool> {
        match self.state.compare_exchange(CHANGED, QUIET, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => Some(true),
            Err(QUIET) => Some(false),
            _ => None,
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn the_compatibility_wake_stops_when_the_reader_identity_changes() {
    let db = Db::in_memory().expect("db");
    let design_id = db.create("Canvas").expect("design").id;
    db.set_editor_focus(&sheet_db::EditorFocus { design_id, ..Default::default() }).expect("focus");
    let pid = std::process::id() as i32;
    let started = sheet_appkit::process_start(pid).expect("process");
    let mut readers = ExistingReaders { processes: vec![(pid, started)], next_check: 0. };
    let mut tx = rune::Tx::default();
    readers.poll(&db, 0., &mut tx);
    assert_eq!(tx.wakes, [Duration::from_secs(10)]);
    readers.processes[0].1 -= 1;
    let mut tx = rune::Tx { clock: 10., ..Default::default() };
    readers.poll(&db, 10., &mut tx);
    assert!(tx.wakes.is_empty() && readers.processes.is_empty());
}
