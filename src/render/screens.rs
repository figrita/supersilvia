// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Outputs an installation shows on displays of their own, under Blackout and Freeze.
//!
//! Both are the mix's ([`crate::mixer::Mixer`]), and a display that shows an Output does not go
//! through the mix. So each such Output is *published* as the mix is: black under Blackout, and
//! under Freeze the picture it had when that began, with the claim that keeps it from being drawn
//! over. It goes on being drawn underneath, so a loop is where it would have been when it is let
//! go. In the editor there are none, and a picture window of an Output is the Output.

use super::lease::Lease;
use super::mixer::MixerJob;
use super::{Picture, Texture};
use crate::graph::NodeId;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

#[derive(Default)]
pub struct Screens {
    on: Arc<BTreeSet<NodeId>>,
    freeze: bool,
    /// The pictures Freeze holds.
    held: HashMap<NodeId, (Picture, Lease)>,
}

impl Screens {
    pub fn sync(&mut self, job: &MixerJob) {
        if self.on != job.screens {
            self.on = Arc::clone(&job.screens);
        }
        self.freeze = job.freeze;
        if !job.freeze {
            self.held.clear();
        }
    }

    pub fn forget(&mut self) {
        self.held.clear();
    }

    /// What `node` is shown as, whose own newest picture is `now`. `dark` is the black texel and
    /// since when, under Blackout, and `lit_since` the tick the last one ended on, so that what
    /// comes after a black is newer than it.
    pub fn shown(
        &mut self,
        node: NodeId,
        now: Option<(Picture, Lease)>,
        dark: Option<(&Texture, u64)>,
        lit_since: u64,
    ) -> Option<(Picture, Lease)> {
        if !self.on.contains(&node) {
            return now;
        }
        if self.freeze
            && !self.held.contains_key(&node)
            && let Some(now) = &now
        {
            self.held.insert(node, now.clone());
        }
        let (mut picture, lease) = self.held.get(&node).cloned().or(now)?;
        if let Some((black, since)) = dark {
            picture.texture = black.clone();
            picture.drawn_tick = Some(since);
        } else {
            picture.drawn_tick = picture.drawn_tick.map(|tick| tick.max(lit_since));
        }
        Some((picture, lease))
    }
}
