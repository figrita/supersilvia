// SPDX-License-Identifier: AGPL-3.0-or-later

//! This user's folders on macOS: `~/Library/Application Support` for preferences and for the
//! log, which is where Apple asks an application to keep files it manages itself, and
//! `~/Documents` for projects, which are the person's own and where they browse to.

use std::path::{Path, PathBuf};

/// What a person sets for [`documents`] to answer.
pub const DOCUMENTS_UNSET: &str = "set HOME";

/// What to do about a folder this user is not allowed into, after saying so: on a Mac it is
/// usually the Documents prompt answered Don't Allow.
pub const DENIED_HINT: Option<&str> =
    Some("allow supersilvia in System Settings ▸ Privacy & Security ▸ Files and Folders");

/// What a folder's name cannot hold: the separator, the byte that ends a C string, and `:`,
/// which the Finder shows as `/` and the older Carbon paths read as a separator.
pub const NOT_IN_NAMES: &[char] = &['/', '\0', ':'];

/// `$HOME/Library/Application Support`. `None` without `$HOME`.
pub fn config() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| {
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
    })
}

/// `$HOME/Library/Application Support`, as [`config`] is. `None` without `$HOME`.
pub fn data() -> Option<PathBuf> {
    config()
}

/// `$HOME/Documents`. `None` without `$HOME`.
pub fn documents() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Documents"))
}

/// Wait until a folder's entries — a rename, a new file — are on the disk.
pub fn sync(dir: &Path) -> std::io::Result<()> {
    std::fs::File::open(dir)?.sync_all()
}

/// Rename `from` over `to`, which no program that has either open stands in the way of here.
///
/// # Errors
/// The system refuses it.
pub fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)
}

/// Open the file at `path`, made if it is not there, and lock it. `None` where another process,
/// or another handle of this one, has it locked. The lock goes with the handle.
///
/// # Errors
/// It cannot be opened, or its drive keeps no locks.
pub fn claim(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    let file = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// Is this a folder itself, no link to one, that belongs to the user running this?
pub fn is_ours(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::symlink_metadata(dir)
        .is_ok_and(|m| m.is_dir() && m.uid() == rustix::process::geteuid().as_raw())
}
