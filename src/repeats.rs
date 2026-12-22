// SPDX-License-Identifier: AGPL-3.0-or-later

//! A line said again and again, logged a few times rather than a few thousand.
//!
//! An error in a frame is an error in every frame, and at sixty a second the log a bug report
//! carries holds nothing else. [`Repeats`] lets a line through when it is new and then each
//! time its count reaches another power of ten, with the count.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

/// How many different lines are counted apart. Past it every new one is counted as one, so a
/// line with a number in it that never repeats is held back too.
const KINDS: usize = 64;

/// The lines said so far, and how many times each.
#[derive(Default)]
pub struct Repeats(Mutex<HashMap<String, u64>>);

impl Repeats {
    /// `line` as it is to be logged, or `None` where it has been said and is held back.
    pub fn say(&self, line: &str) -> Option<String> {
        let mut said = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let key = if said.contains_key(line) || said.len() < KINDS {
            line
        } else {
            ""
        };
        let count = said.entry(key.to_string()).or_default();
        *count += 1;
        match *count {
            1 => Some(line.to_string()),
            n if n == 10u64.pow(n.ilog10()) => Some(match key {
                "" => format!("{line} (and {n} other errors)"),
                _ => format!("{line} ({n} times so far)"),
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_said_every_frame_is_logged_a_handful_of_times() {
        let said = Repeats::default();
        let logged: Vec<String> = (0..36_000).filter_map(|_| said.say("bad bind")).collect();
        assert_eq!(logged.len(), 5, "{logged:?}");
        assert_eq!(logged[0], "bad bind");
        assert_eq!(logged[4], "bad bind (10000 times so far)");
        assert_eq!(said.say("another").as_deref(), Some("another"));
    }

    #[test]
    fn lines_that_never_repeat_are_held_back_too() {
        let said = Repeats::default();
        let logged = (0..36_000)
            .filter_map(|n| said.say(&format!("buffer {n}")))
            .count();
        assert!(logged < 80, "{logged}");
    }
}
