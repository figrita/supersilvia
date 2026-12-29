// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a project says of itself as an installation: which display shows what, when it is started
//! afresh each day, and whether a show controller may ask things of it. Saved with the project, so it
//! can be set up at home, and set in Project ▸ Run as installation….
//!
//! Starting with the computer is not here: that is the computer's, and opening a stranger's project
//! must not install anything ([`crate::platform::autostart`]).

use crate::graph::NodeId;
use serde::{Deserialize, Serialize};

/// A display, as the system names it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Display {
    /// Its maker and model, `Epson EB-L200`; empty where the system says neither.
    #[serde(default)]
    pub name: String,
    /// The socket it is in, `HDMI-A-1`; empty where the system does not say.
    #[serde(default)]
    pub socket: String,
    /// Its size in pixels.
    pub size: (u32, u32),
}

impl Display {
    /// Whether `other` is this display in this socket, whatever its size is now.
    pub fn is(&self, other: &Self) -> bool {
        self.name == other.name && self.socket == other.socket
    }

    /// Its name and its socket, for a line of text.
    pub fn label(&self) -> String {
        match (self.name.as_str(), self.socket.as_str()) {
            ("", "") => format!("a display of {} by {}", self.size.0, self.size.1),
            ("", one) | (one, "") => one.to_owned(),
            (name, socket) => format!("{name} on {socket}"),
        }
    }
}

/// What a display shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shows {
    #[default]
    Nothing,
    Mix,
    Output(NodeId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    pub display: Display,
    pub shows: Shows,
}

/// A project's installation. With no screens, the show is the mix on the display it opens on.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Installation {
    pub screens: Vec<Screen>,
    /// `HH:MM`, by the computer's clock.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart_at: Option<String>,
    /// Whether the show answers `/supersilvia/…` over OSC.
    pub remote: bool,
}

impl Installation {
    /// Nothing has been set, so there is nothing to write.
    pub fn is_unset(&self) -> bool {
        *self == Self::default()
    }

    /// Which of the displays that are there each screen is, by its place in `present`.
    ///
    /// The same display in the same socket first; then one of the same name, where it is the only
    /// one of that name left; then whatever is in the same socket, which is a projector replaced.
    /// So two of one model are told apart by their sockets. Never by size, which says nothing
    /// about which display it is. Each display is given out once.
    pub fn matched(&self, present: &[Display]) -> Vec<Option<usize>> {
        let mut found = vec![None; self.screens.len()];
        let mut left: Vec<usize> = (0..present.len()).collect();
        let mut give = |which: &dyn Fn(&Display, &[usize]) -> Option<usize>| {
            for (screen, found) in self.screens.iter().zip(&mut found) {
                if found.is_none()
                    && let Some(one) = which(&screen.display, &left)
                {
                    left.retain(|i| *i != one);
                    *found = Some(one);
                }
            }
        };
        give(&|want, left| {
            let said = !(want.name.is_empty() && want.socket.is_empty());
            (left.iter().copied()).find(|i| said && present[*i].is(want))
        });
        give(&|want, left| {
            let mut named = (left.iter().copied())
                .filter(|i| !want.name.is_empty() && present[*i].name == want.name);
            named.next().filter(|_| named.next().is_none())
        });
        give(&|want, left| {
            (left.iter().copied())
                .find(|i| !want.socket.is_empty() && present[*i].socket == want.socket)
        });
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(name: &str, socket: &str) -> Display {
        Display {
            name: name.to_owned(),
            socket: socket.to_owned(),
            size: (1920, 1080),
        }
    }

    fn matched(screens: &[(&str, &str)], present: &[(&str, &str)]) -> Vec<Option<usize>> {
        let of = |all: &[(&str, &str)]| -> Vec<Display> {
            all.iter()
                .map(|(name, socket)| display(name, socket))
                .collect()
        };
        let screens = of(screens).into_iter().map(|display| Screen {
            display,
            shows: Shows::Mix,
        });
        Installation {
            screens: screens.collect(),
            ..Installation::default()
        }
        .matched(&of(present))
    }

    #[test]
    fn a_display_is_found_by_its_name_and_its_socket() {
        let set = [("Epson", "HDMI-1"), ("Dell", "DP-1")];
        assert_eq!(matched(&set, &[set[1], set[0]]), [Some(1), Some(0)]);
        // The cables put in the other way round: the name says which is which.
        let swapped = [("Epson", "DP-1"), ("Dell", "HDMI-1")];
        assert_eq!(matched(&set, &swapped), [Some(0), Some(1)]);
        // Another make in the same socket is one that was replaced.
        assert_eq!(matched(&set, &[("Sony", "HDMI-1")]), [Some(0), None]);
        assert_eq!(matched(&set, &[]), [None, None]);
    }

    #[test]
    fn two_of_one_model_are_told_apart_by_their_sockets() {
        let set = [("Epson", "HDMI-1"), ("Epson", "HDMI-2")];
        assert_eq!(matched(&set, &[set[1], set[0]]), [Some(1), Some(0)]);
        assert_eq!(matched(&set, &[set[1]]), [None, Some(0)], "one unplugged");
        // One of them moved: the other is known by its socket, which leaves one of that name.
        let moved = [("Epson", "HDMI-2"), ("Epson", "DP-1")];
        assert_eq!(matched(&set, &moved), [Some(1), Some(0)]);
        // Both moved: nothing says which is which.
        let both = [("Epson", "DP-1"), ("Epson", "DP-2")];
        assert_eq!(matched(&set, &both), [None, None]);
    }

    /// Every display here is of one size, and one the system says nothing about is no match, not
    /// even for a screen that knows as little.
    #[test]
    fn a_size_is_never_a_match() {
        assert_eq!(matched(&[("Epson", "HDMI-1")], &[("Dell", "DP-1")]), [None]);
        assert_eq!(matched(&[("Epson", "HDMI-1")], &[("", "")]), [None]);
        assert_eq!(matched(&[("", "")], &[("", "")]), [None]);
        assert_eq!(matched(&[("", "DP-1")], &[("", "DP-1")]), [Some(0)]);
    }

    #[test]
    fn a_display_is_given_out_once() {
        let set = [("Epson", "HDMI-1"), ("Epson", "HDMI-1")];
        assert_eq!(matched(&set, &set[..1]), [Some(0), None]);
        // A screen that has its display leaves no other to be taken by the socket.
        let set = [("Dell", "HDMI-1"), ("Epson", "HDMI-1")];
        assert_eq!(matched(&set, &[("Epson", "HDMI-1")]), [None, Some(0)]);
    }
}
