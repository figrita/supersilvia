// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a show controller may ask of an installation's show: the five addresses under
//! `/supersilvia/`, and no other.
//!
//! **An ask is a stranger's**, and as many as the network carries may arrive. Of each kind the
//! latest is kept and the rest are forgotten, so a flood holds no more than one message does, and
//! no word of it reaches anything but the name of a workspace to look for.
//!
//! A [`Remote`] is a hold on the listener as an ear is, and the show's alone (`app::kiosk`): with
//! none, these addresses are like any other.

use super::Message;
use std::sync::{Arc, Mutex};
use std::time::Instant;

const BLACKOUT: &str = "/supersilvia/blackout";
const FREEZE: &str = "/supersilvia/freeze";
const WORKSPACE: &str = "/supersilvia/workspace";
const RESTART: &str = "/supersilvia/restart";

/// What was asked since the last take, the latest of each.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Asked {
    pub blackout: Option<bool>,
    pub freeze: Option<bool>,
    /// The name of a workspace, as it was sent.
    pub workspace: Option<String>,
}

/// The listener's side of a [`Remote`].
pub(super) struct Desk {
    /// When the show began to listen.
    pub began: Instant,
    asked: Mutex<Asked>,
    restart: Box<dyn Fn() + Send + Sync>,
}

impl Desk {
    pub fn hear(&self, message: &Message) {
        let mut asked = super::lock(&self.asked);
        match message.address.as_str() {
            BLACKOUT => asked.blackout = switch(message).or(asked.blackout),
            FREEZE => asked.freeze = switch(message).or(asked.freeze),
            WORKSPACE => {
                // A workspace named 2 may be sent as the number.
                let name = message.words.clone().unwrap_or_else(|| message.says());
                asked.workspace = Some(name);
            }
            // A button sends a 0 as it is let go, which asks nothing.
            RESTART if switch(message) == Some(true) => (self.restart)(),
            _ => {}
        }
    }
}

/// On or off: a number, one written as words, or nothing at all, which is on. `None` for other
/// words.
fn switch(message: &Message) -> Option<bool> {
    let number = match (message.numbers.first(), &message.words) {
        (Some(number), _) => *number,
        (None, None) => 1.0,
        (None, Some(words)) => words.trim().parse().ok()?,
    };
    Some(number != 0.0)
}

/// The show's hold on the listener, open until it is dropped.
pub struct Remote(pub(super) Arc<Desk>);

impl Remote {
    pub(super) fn new(restart: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(Desk {
            began: Instant::now(),
            asked: Mutex::default(),
            restart: Box::new(restart),
        }))
    }

    /// What was asked since the last take.
    pub fn take(&self) -> Asked {
        std::mem::take(&mut super::lock(&self.0.asked))
    }
}

#[cfg(test)]
mod tests {
    use super::{Asked, Remote};
    use crate::osc::Message;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn after(sent: &[(&str, &str)]) -> (Asked, u32) {
        let restarts = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&restarts);
        let remote = Remote::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
        });
        for (address, says) in sent {
            remote.0.hear(&Message::typed(address, says));
        }
        let asked = remote.take();
        assert_eq!(remote.take(), Asked::default(), "taken once");
        (asked, restarts.load(Ordering::Relaxed))
    }

    #[test]
    fn a_switch_is_a_number_or_nothing_which_is_on() {
        for (says, on) in [
            ("", Some(true)),
            ("1", Some(true)),
            ("0.5", Some(true)),
            ("0", Some(false)),
            ("off please", None),
        ] {
            let (asked, _) = after(&[
                ("/supersilvia/blackout", says),
                ("/supersilvia/freeze", says),
            ]);
            assert_eq!((asked.blackout, asked.freeze), (on, on), "{says:?}");
        }
        let words = Message {
            address: "/supersilvia/blackout".into(),
            words: Some("0".into()),
            ..Message::default()
        };
        assert_eq!(super::switch(&words), Some(false), "sent as a string");
    }

    #[test]
    fn the_latest_of_each_is_what_is_kept() {
        let mut sent = vec![("/supersilvia/workspace", "Tunnel"); 1000];
        sent.push(("/supersilvia/blackout", "1"));
        sent.push(("/supersilvia/blackout", "0"));
        sent.push(("/supersilvia/blackout", "what"));
        sent.push(("/supersilvia/workspace", "2"));
        let (asked, _) = after(&sent);
        assert_eq!(asked.blackout, Some(false));
        assert_eq!(asked.freeze, None);
        assert_eq!(asked.workspace.as_deref(), Some("2"));
    }

    #[test]
    fn a_restart_is_asked_by_a_press_and_not_by_its_release() {
        let restart = "/supersilvia/restart";
        assert_eq!(after(&[(restart, "")]).1, 1);
        assert_eq!(after(&[(restart, "1"), (restart, "0")]).1, 1);
    }

    #[test]
    fn no_other_address_asks_anything() {
        for address in [
            "/supersilvia",
            "/supersilvia/",
            "/supersilvia/open",
            "/supersilvia/blackout/1",
            "/Supersilvia/blackout",
            "/blackout",
        ] {
            assert_eq!(after(&[(address, "1")]), (Asked::default(), 0), "{address}");
        }
    }
}
