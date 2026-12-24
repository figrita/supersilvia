// SPDX-License-Identifier: AGPL-3.0-or-later

//! The installed font families, as fontconfig lists them.
//!
//! The Text node's letters are pango's, through GStreamer's `textoverlay`, and pango finds a
//! family through the same fontconfig — so a name on this list is one it will draw.

use std::ffi::{CString, c_char, c_int, c_void};
use std::io::Write as _;
use std::os::fd::{AsRawFd as _, IntoRawFd as _};

// In the library the `fontconfig` crate links. It has no function for this one.
unsafe extern "C" {
    fn FcConfigAppFontAddFile(config: *mut c_void, file: *const c_char) -> c_int;
}

/// Add a font to the ones fontconfig finds in this process.
///
/// fontconfig takes a font by the path of its file, and opens that again whenever the font is
/// used. This one's is a file in memory: there is none to write first, to clean up after or to
/// have changed or deleted by somebody else meanwhile.
///
/// # Errors
/// There is no memory for it, or fontconfig cannot read it.
pub fn add(name: &str, font: &[u8]) -> std::io::Result<()> {
    let memory = rustix::fs::memfd_create(name, rustix::fs::MemfdFlags::CLOEXEC)?;
    let mut file = std::fs::File::from(memory);
    file.write_all(font)?;
    let path = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    // SAFETY: the path is a string that ends in a NUL and outlives the call, which copies what it
    // keeps. No configuration is the one in use, which the call makes first where there is none.
    let added = unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), path.as_ptr()) };
    if added == 0 {
        return Err(std::io::Error::other("fontconfig does not take it"));
    }
    // Open until the process ends, as the path is of no use without it.
    let _ = file.into_raw_fd();
    Ok(())
}

/// Every installed family's first name, sorted without regard to case, each once. `None`
/// where fontconfig cannot be loaded.
pub fn installed() -> Option<Vec<String>> {
    use fontconfig::{FC_FAMILY, Fontconfig, ObjectSet, Pattern, list_fonts};
    let fc = Fontconfig::new()?;
    let mut objects = ObjectSet::new(&fc).ok()?;
    objects.add(FC_FAMILY).ok()?;
    let fonts = list_fonts(&Pattern::new(&fc).ok()?, Some(&objects)).ok()?;
    let mut names: Vec<String> = fonts
        .iter()
        .filter_map(|p| p.get_string(FC_FAMILY).ok().map(str::to_string))
        .collect();
    names.sort();
    names.dedup();
    names.sort_by_key(|n| n.to_lowercase());
    Some(names)
}
