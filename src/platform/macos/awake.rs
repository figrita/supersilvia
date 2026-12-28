// SPDX-License-Identifier: AGPL-3.0-or-later

//! The screen kept on, by an `NSProcessInfo` activity, which also keeps App Nap away.

use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

/// Keep the screen on and the computer from sleeping until the process ends.
pub fn keep(reason: &'static str) {
    let options = NSActivityOptions::UserInitiated | NSActivityOptions::IdleDisplaySleepDisabled;
    let activity = NSProcessInfo::processInfo()
        .beginActivityWithOptions_reason(options, &NSString::from_str(reason));
    // The activity lasts as long as what it handed back, which is the process.
    std::mem::forget(activity);
}
