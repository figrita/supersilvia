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
}
