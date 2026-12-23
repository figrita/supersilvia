// SPDX-License-Identifier: AGPL-3.0-or-later

//! This user's folders on Windows, as the shell's Known Folders name them: the roaming
//! `AppData` for preferences, which follows a person to another machine of the same domain;
//! the local `AppData` for the log, which stays on this one; and the Documents folder for
//! projects, wherever the person or OneDrive has moved it.
//!
//! **Asked of the shell, not built from variables.** `%APPDATA%` and `%USERPROFILE%` name the
//! default places, and a Documents folder moved in its Properties, or into OneDrive by its
//! backup, is somewhere else; `SHGetKnownFolderPath` answers where it is.

use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_IO_PENDING, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0};
use windows::Win32::UI::Shell::{
    FOLDERID_Documents, FOLDERID_LocalAppData, FOLDERID_RoamingAppData, KF_FLAG_DEFAULT,
    SHGetKnownFolderPath,
};
use windows::core::GUID;

/// What a person sets for [`documents`] to answer.
pub const DOCUMENTS_UNSET: &str = "give Documents a location in its Properties";

/// What to do about a folder this user is not allowed into, after saying so: on Windows it is
/// usually Controlled folder access, which keeps every app it does not know out of Documents.
pub const DENIED_HINT: Option<&str> = Some(
    "allow supersilvia in Windows Security ▸ Virus & threat protection ▸ Ransomware protection",
);

/// What a folder's name cannot hold: the separators, the characters the shell reserves, and
/// the byte that ends a C string.
pub const NOT_IN_NAMES: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0'];

/// The roaming `AppData`. `None` where the shell names none.
pub fn config() -> Option<PathBuf> {
    known(&FOLDERID_RoamingAppData)
}

/// The local `AppData`. `None` where the shell names none.
pub fn data() -> Option<PathBuf> {
    known(&FOLDERID_LocalAppData)
}

/// The Documents folder, wherever it has been moved. `None` where the shell names none.
pub fn documents() -> Option<PathBuf> {
    known(&FOLDERID_Documents)
}

/// Where the shell says a Known Folder is, for this user.
fn known(folder: &GUID) -> Option<PathBuf> {
    // SAFETY: `folder` is one of the shell's own folder IDs, alive for the call, and no token
    // is passed, which is the calling user's.
    let path = unsafe { SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None) }.ok()?;
    // SAFETY: on success the shell hands back a NUL-terminated wide string it allocated, read
    // here before it is freed below.
    let read = unsafe { path.to_string() };
    // SAFETY: the string is the shell's, allocated with the COM allocator, and freed once,
    // after its last read.
    unsafe { CoTaskMemFree(Some(path.as_ptr().cast())) };
    read.ok().map(PathBuf::from)
}

/// Nothing to wait for: a folder cannot be opened as a file here, `File::open` answering
/// *Access is denied*, and flushing one takes a handle an ordinary program has no use for.
/// NTFS keeps a rename whole through a crash by its own journal.
pub fn sync(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}

/// How many times [`replace`] is tried, and the wait between two: a second in all, in which a
/// virus scanner, a search indexer or a folder's backup lets go, or is not going to.
const REPLACES: u32 = 20;
const REPLACE_WAIT: std::time::Duration = std::time::Duration::from_millis(50);

/// Rename `from` over `to`, tried for a second while the system refuses because another program
/// has either open, which it does here where Linux and macOS do not.
///
/// # Errors
/// It is still refused, or was refused for another reason.
pub fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 1..REPLACES {
        match std::fs::rename(from, to) {
            Err(e) if is_held(&e) => std::thread::sleep(REPLACE_WAIT),
            done => return done,
        }
    }
    std::fs::rename(from, to)
}

/// Whether an error is one a file held open by another program gives: access denied, a sharing
/// violation, or a lock on part of it.
fn is_held(e: &std::io::Error) -> bool {
    [
        ERROR_ACCESS_DENIED,
        ERROR_SHARING_VIOLATION,
        ERROR_LOCK_VIOLATION,
    ]
    .iter()
    .any(|held| e.raw_os_error() == i32::try_from(held.0).ok())
}

/// Is this a folder itself, no link or junction to one? The folders asked about are in the temp
/// folder, which is each user's own here.
pub fn is_ours(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir())
}

/// Where the byte [`claim`] locks is: far past the end of any file.
const LOCKED_AT: u64 = 1 << 62;

/// Open the file at `path`, made if it is not there, and lock it. `None` where another process,
/// or another handle of this one, has it locked. The lock goes with the handle.
///
/// **One byte far past the file's end is locked, over a handle that only reads.** A lock here
/// stops every other handle reading what it covers, so one over the whole file, as
/// `File::try_lock` takes, can stop whoever copies or packs the folder the file is in; and a
/// handle that writes stops whoever opens the file without allowing for writers.
///
/// # Errors
/// It cannot be opened, or its drive keeps no locks.
pub fn claim(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    use std::os::windows::io::AsRawHandle as _;
    if !path.exists() {
        let made = std::fs::File::options()
            .write(true)
            .create_new(true)
            .open(path);
        if let Err(e) = made
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e);
        }
    }
    let file = std::fs::File::open(path)?;
    let mut at = OVERLAPPED {
        Anonymous: OVERLAPPED_0 {
            Anonymous: OVERLAPPED_0_0 {
                Offset: LOCKED_AT as u32,
                OffsetHigh: (LOCKED_AT >> 32) as u32,
            },
        },
        ..OVERLAPPED::default()
    };
    // SAFETY: the handle is `file`'s, open for the call, and was not opened for overlapped
    // work, so the call is over with `at`, which outlives it, once it returns.
    let locked = unsafe {
        LockFileEx(
            HANDLE(file.as_raw_handle()),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            None,
            1,
            0,
            &raw mut at,
        )
    };
    match locked {
        Ok(()) => Ok(Some(file)),
        Err(e)
            if [ERROR_LOCK_VIOLATION, ERROR_IO_PENDING]
                .iter()
                .any(|held| held.to_hresult() == e.code()) =>
        {
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt as _;

    /// A claimed file is claimed once, and is read, copied and opened by a program that allows
    /// for no writers as if it were not.
    #[test]
    fn a_claimed_file_is_still_read_and_copied() {
        /// `FILE_SHARE_READ`.
        const READERS_ONLY: u32 = 1;
        let dir = std::env::temp_dir().join(format!("supersilvia-claim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".lock");
        for text in ["", "a few bytes"] {
            std::fs::write(&path, text).unwrap();
            let held = claim(&path).unwrap().expect("nobody has it");
            assert!(claim(&path).unwrap().is_none(), "it is had");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            std::fs::copy(&path, dir.join("copy")).unwrap();
            let strict = std::fs::File::options()
                .read(true)
                .share_mode(READERS_ONLY)
                .open(&path);
            assert!(strict.is_ok(), "{strict:?}");
            drop((held, strict));
            assert!(claim(&path).unwrap().is_some(), "it is let go of");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
