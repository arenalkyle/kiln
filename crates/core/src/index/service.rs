//! Keeps an [`Index`] current while the app runs: watches `tickets/` and syncs after changes.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use notify::RecursiveMode;
use notify_debouncer_mini::{Debouncer, new_debouncer};

use super::{Index, SyncReport};
use crate::error::{Error, Result};

const DEBOUNCE: Duration = Duration::from_millis(200);

/// Owns an [`Index`] and a file watcher on `tickets/`. Dropping it stops the watcher.
pub struct IndexService {
    index: Arc<Mutex<Index>>,
    _debouncer: Debouncer<notify::RecommendedWatcher>,
}

fn lock(index: &Mutex<Index>) -> MutexGuard<'_, Index> {
    index.lock().unwrap_or_else(|e| e.into_inner())
}

impl IndexService {
    /// Syncs once, then watches. `on_sync` runs on the watcher thread after each sync that
    /// changed something (including renumbering).
    ///
    /// At `let report = lock(&shared).sync();`: Any event (or watcher error) is a reason to
    /// re-scan; sync is cheap when idle.
    pub fn start(mut index: Index, on_sync: impl Fn(&SyncReport) + Send + 'static) -> Result<Self> {
        let dir = index.workspace().tickets_dir();
        std::fs::create_dir_all(&dir).map_err(|e| Error::io("create", &dir, e))?;
        index.sync()?;
        let index = Arc::new(Mutex::new(index));
        let shared = Arc::clone(&index);
        let mut debouncer = new_debouncer(DEBOUNCE, move |_events| {
            let report = lock(&shared).sync();
            if let Ok(report) = report
                && report.changed()
            {
                on_sync(&report);
            }
        })
        .map_err(|e| Error::Watch(e.to_string()))?;
        debouncer
            .watcher()
            .watch(&dir, RecursiveMode::NonRecursive)
            .map_err(|e| Error::Watch(e.to_string()))?;
        Ok(Self {
            index,
            _debouncer: debouncer,
        })
    }

    /// Locked access to the index (keep it short: the watcher thread needs it to sync).
    pub fn index(&self) -> MutexGuard<'_, Index> {
        lock(&self.index)
    }
}
