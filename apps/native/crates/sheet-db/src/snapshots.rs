//! Immutable snapshots shared by the editor and the server's SQLite connections.
//! The database still decides which revision is current, including after a write
//! by a different process.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::Duration;

use sheet_model::Document;

use crate::{Applied, Db};

type Wake = Arc<dyn Fn() + Send + Sync>;

struct Snapshot {
    design: String,
    draft: Option<String>,
    revision: i64,
    document: Arc<Document>,
}

#[derive(Default)]
pub(super) struct Shared {
    recent: Mutex<Vec<Snapshot>>,
    writer: Mutex<()>,
    changed: Condvar,
    generation: Mutex<u64>,
    wake: Mutex<Option<Wake>>,
}

impl Shared {
    pub(super) fn for_file(file: Option<&str>) -> Arc<Self> {
        // Keep no documents alive after the last connection closes. In-memory
        // connections (and paths SQLite cannot represent) each get their own state.
        static FILES: Mutex<Vec<(String, Weak<Shared>)>> = Mutex::new(Vec::new());
        let Some(file) = file.filter(|p| !p.is_empty()) else {
            return Arc::default();
        };
        let mut files = FILES.lock().unwrap_or_else(|e| e.into_inner());
        files.retain(|(_, weak)| weak.strong_count() != 0);
        if let Some(shared) = files.iter().find(|(p, _)| p == file).and_then(|(_, s)| s.upgrade()) {
            return shared;
        }
        let shared = Arc::new(Self::default());
        files.push((file.to_owned(), Arc::downgrade(&shared)));
        shared
    }

    /// Pin the candidate until the SQLite query finishes. A newer commit may
    /// replace this entry between the query and decoding its result.
    pub(super) fn latest(&self, design: &str, draft: Option<&str>) -> Option<(i64, Arc<Document>)> {
        let recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        recent.iter().rev().find(|s| {
            s.design == design && s.draft.as_deref() == draft
        }).map(|s| (s.revision, s.document.clone()))
    }

    pub(super) fn get(&self, design: &str, draft: Option<&str>, revision: i64) -> Option<Arc<Document>> {
        self.latest(design, draft).and_then(|(rev, doc)| (rev == revision).then_some(doc))
    }

    pub(super) fn remember(&self, design: &str, draft: Option<&str>, revision: i64, document: Arc<Document>) -> Arc<Document> {
        // Coalesce concurrent cold reads to one identity. A delayed reader must
        // never evict a newer commit. Drop the old tree outside the lock.
        const KEPT: usize = 4;
        let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        let old = if let Some(i) = recent.iter().position(|s| s.design == design && s.draft.as_deref() == draft) {
            match recent[i].revision.cmp(&revision) {
                std::cmp::Ordering::Equal => return recent[i].document.clone(),
                std::cmp::Ordering::Greater => return document,
                std::cmp::Ordering::Less => Some(recent.remove(i)),
            }
        } else if recent.len() == KEPT {
            Some(recent.remove(0))
        } else {
            None
        };
        recent.push(Snapshot { design: design.into(), draft: draft.map(str::to_owned), revision, document: document.clone() });
        drop(recent);
        drop(old);
        document
    }

    /// SQLite serializes writers anyway. Queue in-process edits here so a
    /// burst of clients doesn't spin through SQLite's escalating busy sleeps.
    /// SQLite still arbitrates other processes and validates the CAS.
    pub(super) fn writer(&self) -> MutexGuard<'_, ()> {
        self.writer.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Call only after SQLite has committed both the document and its transaction log.
    pub(super) fn publish(&self, writer: MutexGuard<'_, ()>, design: &str, draft: Option<&str>, applied: &Applied) {
        let Applied::Applied { revision, document, .. } = applied else { return };
        self.remember(design, draft, *revision, document.clone());
        drop(writer); // Never hold the write lock during a callback.
        self.signal();
    }

    /// Other committed writes can invalidate a list or a version without
    /// producing an Applied transaction to cache.
    pub(super) fn signal(&self) {
        let mut generation = self.generation.lock().unwrap_or_else(|e| e.into_inner());
        *generation = generation.wrapping_add(1);
        drop(generation);
        self.changed.notify_all();
        let wake = self.wake.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(wake) = wake {
            wake();
        }
    }
}

impl Db {
    /// Drop the library's reference to this design and its drafts when its
    /// tab closes. Active readers keep their own immutable snapshots.
    pub fn release_snapshots(&self, design: &str) {
        let mut recent = self.shared.recent.lock().unwrap_or_else(|e| e.into_inner());
        let mut retired = Vec::new();
        for index in (0..recent.len()).rev() {
            if recent[index].design == design {
                retired.push(recent.remove(index));
            }
        }
        drop(recent);
        drop(retired);
    }

    /// A previously read revision, if it is still resident. This is only an
    /// identity hint for derived data. It says nothing about the current revision.
    pub fn snapshot_at(&self, design: &str, draft: Option<&str>, revision: i64) -> Option<Arc<Document>> {
        self.shared.get(design, draft, revision)
    }

    /// Save is also used inside larger transactions. Only their outer commit
    /// may publish a change, since the rest of the transaction can still fail.
    pub(super) fn signal_if_committed(&self) {
        if self.conn.is_autocommit() {
            self.shared.signal();
        }
    }

    /// Wake the local editor on a committed edit. A wake is only a hint to check SQLite.
    pub fn on_edit(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.shared.wake.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(wake));
    }

    /// Read before querying the revision so a commit during that query cannot be missed.
    pub fn edit_generation(&self) -> u64 {
        *self.shared.generation.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Wait for a local commit, with a timeout for changes from other processes.
    pub fn wait_for_edit(&self, seen: u64, timeout: Duration) {
        let generation = self.shared.generation.lock().unwrap_or_else(|e| e.into_inner());
        drop(self.shared.changed.wait_timeout_while(generation, timeout, |g| *g == seen));
    }
}
