// SPDX-License-Identifier: AGPL-3.0-or-later

//! The installed font families on macOS, as AppKit's collection of every available font
//! lists them.
//!
//! **`NSFontCollection`, not `NSFontManager`.** The manager's `availableFontFamilies` is the
//! same list, name for name, but objc2 holds the manager to the main thread, and the menu is
//! first asked for on whichever thread draws it first: the editor's, which is the main thread,
//! or a test's, which is not. The collection and its descriptors may be read on any thread.
//!
//! The Text node's letters are pango's, through GStreamer's `textoverlay`, and pango on macOS
//! finds a family through Core Text, which is the list AppKit reads — so a name on this list
//! is one it will draw. `video/text.rs` draws one to hold that.

use objc2_app_kit::NSFontCollection;
use objc2_core_foundation::CFURL;
use objc2_foundation::NSString;
use std::ffi::c_void;
use std::io::{Error, Result};

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTFontManagerRegisterFontsForURL(
        font: &CFURL,
        scope: u32,
        error: *mut *const c_void,
    ) -> bool;
}

/// `kCTFontManagerScopeProcess`: there for this process, and gone with it.
const THIS_PROCESS: u32 = 1;

/// Add a font to the ones Core Text finds in this process, out of a file beside the app's log.
///
/// The file is written where it is not there or is another font, and stays, since Core Text reads
/// it for as long as the app runs.
///
/// # Errors
/// The file cannot be written, or Core Text does not take it.
pub fn add(name: &str, font: &[u8]) -> Result<()> {
    let folder = super::dirs::data().ok_or_else(|| Error::other("no folder to keep it in"))?;
    let folder = folder.join("supersilvia").join("fonts");
    let file = folder.join(name);
    if std::fs::read(&file).ok().as_deref() != Some(font) {
        std::fs::create_dir_all(&folder)?;
        let part = folder.join(format!("{name}.{}", std::process::id()));
        std::fs::write(&part, font)?;
        std::fs::rename(&part, &file)?;
    }
    let url = CFURL::from_file_path(&file).ok_or_else(|| Error::other("its path is not a URL"))?;
    // SAFETY: the URL outlives the call, and no error is asked for where there is nowhere to put
    // one, which Core Text allows.
    if unsafe { CTFontManagerRegisterFontsForURL(&url, THIS_PROCESS, std::ptr::null_mut()) } {
        Ok(())
    } else {
        Err(Error::other("Core Text does not take it, or has it"))
    }
}

/// Every installed family's name, sorted without regard to case, each once. `None` where
/// AppKit hands back no descriptors.
pub fn installed() -> Option<Vec<String>> {
    let descriptors =
        NSFontCollection::fontCollectionWithAllAvailableDescriptors().matchingDescriptors()?;
    // AppKit's `NSFontFamilyAttribute` is an extern static, which Rust reads only in `unsafe`;
    // its value is this string, which is also Core Text's `kCTFontFamilyNameAttribute`.
    let family = NSString::from_str("NSFontFamilyAttribute");
    let mut names: Vec<String> = descriptors
        .iter()
        .filter_map(|d| d.objectForKey(&family))
        .filter_map(|name| name.downcast::<NSString>().ok())
        .map(|name| name.to_string())
        .collect();
    names.sort();
    names.dedup();
    names.sort_by_key(|n| n.to_lowercase());
    Some(names)
}
