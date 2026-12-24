// SPDX-License-Identifier: AGPL-3.0-or-later

//! A row of a timeline that is one number, which moves by keys: what an automation row's node
//! holds. Its keys are counted from the timeline's first frame.

use super::Fps;
use super::curve::Curve;
use crate::graph::{ControlRange, NodeId};
use serde::{Deserialize, Serialize};

/// The keys of the automation rows of one timeline, by the nodes those are.
pub type Automations = Vec<(NodeId, Curve)>;

/// Every key at the moment it was at, to the nearest frame, with the timeline at another rate.
pub fn retimed(mut rows: Automations, from: Fps, to: Fps) -> Automations {
    for (_, keys) in &mut rows {
        keys.retime(|at| to.nearest(from.seconds(at)));
    }
    rows
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Automation {
    /// What the number it was made for is called.
    pub name: String,
    /// That number's ends and step, and whether it goes evenly by ratio between them.
    pub range: ControlRange,
    #[serde(default, skip_serializing_if = "super::is_default")]
    pub log: bool,
    pub keys: Curve,
}

impl Automation {
    /// The number on this frame of the timeline, or a part of one. A moment a rounding error
    /// short of a key is on it.
    pub fn at(&self, frame: f64) -> f32 {
        let least = f64::from(self.range.min);
        let log = self.log && least > 0.0;
        self.keys.by(frame + 1e-6, |from, to, gone| {
            if log {
                let (from, to) = (from.max(least), to.max(least));
                from * (to / from).powf(gone)
            } else {
                (to - from).mul_add(gone, from)
            }
        })
    }
}
