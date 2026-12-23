// SPDX-License-Identifier: AGPL-3.0-or-later

//! What Linux and macOS ask of the system in the same words: the half of
//! [`crate::platform::dirs`] that is POSIX's, and the thread's own CPU clock,
//! `CLOCK_THREAD_CPUTIME_ID`.

use std::path::Path;
use std::time::Duration;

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

/// The calling thread's own CPU time: the clock that stands still while the thread is blocked.
pub fn thread_cpu() -> Duration {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::new(
        u64::try_from(t.tv_sec).unwrap_or(0),
        u32::try_from(t.tv_nsec).unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The system's folders are another user's, and a link to one of our own is not a folder.
    #[test]
    fn a_folder_is_ours_where_this_user_owns_it() {
        let dir = std::env::temp_dir().join(format!("ssv-dirs-ours-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("own")).unwrap();
        std::os::unix::fs::symlink(dir.join("own"), dir.join("link")).ok();
        assert!(is_ours(&dir.join("own")));
        assert!(!is_ours(&dir.join("link")));
        assert!(!is_ours(&dir.join("gone")));
        if !rustix::process::geteuid().is_root() {
            assert!(!is_ours(Path::new("/usr")));
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
