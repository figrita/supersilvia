// SPDX-License-Identifier: AGPL-3.0-or-later

//! Whose a project folder is while it is open: one supersilvia's, or two at once.
//!
//! **A lock on a file in the folder, `.lock`, and never the file itself.** The system lets go
//! of the lock when the process that took it ends, however it ends, so one that was killed
//! leaves nothing to clear and a `.lock` left lying says nothing. It is a warning and never a
//! refusal: a folder on a drive that keeps no locks, or that cannot be written, opens as if
//! nobody else had it.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};

/// The file in a project folder that is locked while the project is open.
pub const LOCK: &str = ".lock";

/// The folders this process has locked. One process opens a project it has open again without
/// finding itself in the way.
static HELD: LazyLock<Mutex<HashMap<PathBuf, Weak<File>>>> = LazyLock::new(Mutex::default);

/// A project folder held open. The lock goes with the last of them.
#[derive(Debug, Default, Clone)]
pub enum Hold {
    /// This process has the folder's lock.
    Ours { _lock: Arc<File> },
    /// Another process has it: the project is open there too.
    Elsewhere,
    /// There is no project there yet, or its folder takes no locks.
    #[default]
    Unknown,
}

impl Hold {
    /// Take the lock of the project folder `root`, where nobody else has it. Never waits.
    pub fn take(root: &Path) -> Self {
        let Ok(key) = root.canonicalize() else {
            return Self::Unknown;
        };
        if !crate::project::Project::is_project(&key) {
            return Self::Unknown;
        }
        let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = held.get(&key).and_then(Weak::upgrade) {
            return Self::Ours { _lock: lock };
        }
        let path = key.join(LOCK);
        crate::folder::clear_the_way(&path);
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path);
        let taken = file.and_then(|file| match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        });
        match taken {
            Ok(Some(file)) => {
                let lock = Arc::new(file);
                held.insert(key, Arc::downgrade(&lock));
                Self::Ours { _lock: lock }
            }
            Ok(None) => Self::Elsewhere,
            Err(e) => {
                log::info!("no lock on {}: {e}", path.display());
                Self::Unknown
            }
        }
    }

    /// Whether another process has the project open.
    pub fn is_elsewhere(&self) -> bool {
        matches!(self, Self::Elsewhere)
    }
}
