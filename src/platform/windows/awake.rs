// SPDX-License-Identifier: AGPL-3.0-or-later

//! The screen kept on, by `SetThreadExecutionState`, which holds for as long as the thread that
//! called it lives.

use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};

/// Keep the screen on and the computer from sleeping until the process ends: called on the main
/// thread.
pub fn keep(_reason: &'static str) {
    // SAFETY: it takes flags alone, and touches no memory of ours.
    let was = unsafe {
        SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED)
    };
    if was.0 == 0 {
        log::warn!("Windows was not asked to keep the screen on");
    }
}
