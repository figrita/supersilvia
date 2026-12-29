// SPDX-License-Identifier: AGPL-3.0-or-later

//! The file that starts this app again: for a restart, for the show of an installation and for
//! starting with the computer.
//!
//! It is the AppImage itself where one is running (`$APPIMAGE`), since the binary inside it is
//! on a mount that goes with this process; otherwise [`std::env::current_exe`], which on Linux
//! names a binary rebuilt since it started with ` (deleted)` after it, and then the path without
//! that is the one started.

use std::path::PathBuf;

/// The variable an AppImage's runtime sets to the image's own path.
const APPIMAGE_ENV: &str = "APPIMAGE";

/// The executable to start: the AppImage where one is running, and otherwise this process's own.
///
/// # Errors
/// The system does not say what this process is.
pub fn executable() -> std::io::Result<PathBuf> {
    if let Some(image) = std::env::var_os(APPIMAGE_ENV).filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(image));
    }
    Ok(undeleted(std::env::current_exe()?))
}

/// `exe` without the ` (deleted)` Linux puts after a binary replaced since it started, where
/// that is what it carries and the file under the name without it is there.
fn undeleted(exe: PathBuf) -> PathBuf {
    if exe.exists() {
        return exe;
    }
    exe.to_str()
        .and_then(|s| s.strip_suffix(" (deleted)"))
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .unwrap_or(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_binary_is_started_from_the_name_it_had() {
        let dir = std::env::temp_dir().join(format!("ssw-program-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("supersilvia");
        std::fs::write(&exe, b"").unwrap();
        let deleted = PathBuf::from(format!("{} (deleted)", exe.display()));
        assert_eq!(undeleted(deleted), exe);
        assert_eq!(undeleted(exe.clone()), exe);
        let gone = dir.join("gone (deleted)");
        assert_eq!(
            undeleted(gone.clone()),
            gone,
            "nothing there: left as it was"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
