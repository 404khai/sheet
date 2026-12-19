use std::io;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use sheet_db::Db;

const QUIET: u8 = 0;
const CHANGED: u8 = 1;
const FAILED: u8 = 2;

pub(crate) struct StoreWatch {
    _cancel: UnixStream,
    state: Arc<AtomicU8>,
}

impl StoreWatch {
    pub fn start(db: &Db, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        let path = db.database_path().ok_or_else(|| io::Error::other("No database file."))?.to_owned();
        let mut wal = path.as_os_str().to_owned();
        wal.push("-wal");
        let (mut watch, cancel) = sheet_appkit::FileWatch::new(wal.as_ref())?;
        let state = Arc::new(AtomicU8::new(CHANGED));
        let signal = state.clone();
        std::thread::Builder::new().name("sheet-store-watch".into()).spawn(move || {
            sheet_render::workers::background_thread();
            let mut run = || -> io::Result<()> {
                let mut reader = Db::open_worker(&path).map_err(io::Error::other)?;
                while watch.wait()? {
                    std::thread::sleep(Duration::from_millis(16));
                    while let Err(error) = reader.wait_for_writer() {
                        if !error.is_busy() {
                            return Err(io::Error::other(error));
                        }
                        if Arc::strong_count(&signal) == 1 {
                            return Ok(());
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    if signal.swap(CHANGED, Ordering::AcqRel) == QUIET {
                        wake();
                    }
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
