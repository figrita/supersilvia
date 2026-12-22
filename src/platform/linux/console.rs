// SPDX-License-Identifier: AGPL-3.0-or-later

//! The terminal the app was started from, on Linux, where every process has its streams from
//! whoever started it and there is nothing to join.

/// Nothing: what is printed already reaches the terminal.
pub fn attach() {}
