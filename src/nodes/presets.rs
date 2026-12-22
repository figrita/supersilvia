// SPDX-License-Identifier: AGPL-3.0-or-later

//! A node's presets: a run of nine action inputs under a **Presets** heading that folds.
//!
//! **A preset is an action input like any other**, so a hand presses it, a cable from a clock
//! or a sequencer fires it, and a MIDI pad binds to it. The heading starts closed, as Timing
//! and Per copy do, and a cable into a folded row gathers on the heading's own edge.
//!
//! What a preset sets is the node's own to say. It lands on the node's knobs and options from
//! the tick, through [`TickContext::write_control`] and [`TickContext::write_option`], where it
//! reads, saves and undoes as a hand's change does.

use crate::graph::NodeId;
use crate::graph::PortType::Action;
use crate::nodes::{Control, Gate, InputDef, OptionDef, OptionKind, TickContext};

/// The heading the preset rows fold under: closed on a new node.
pub const HEADING: OptionDef =
    OptionDef::heading("presets", "Presets", false, OptionKind::Presentation);

/// The row headings a node with presets declares: the one [`HEADING`].
pub const ROW_HEADINGS: &[&str] = &[HEADING.key];

/// How many presets a node has.
pub const COUNT: usize = 9;

/// The preset inputs' keys, in order.
pub const KEYS: [&str; COUNT] = [
    "preset1", "preset2", "preset3", "preset4", "preset5", "preset6", "preset7", "preset8",
    "preset9",
];

/// Preset `index`'s input, its button captioned `label`.
pub const fn row(index: usize, label: &'static str) -> InputDef {
    InputDef {
        key: KEYS[index],
        label,
        ty: Action,
        control: Control::Press,
    }
}

/// Whether an input folds under the Presets heading.
pub fn is_row(key: &str) -> bool {
    KEYS.contains(&key)
}

/// The nine buttons as the node's tick last saw a hand on them.
#[derive(Debug, Default)]
pub struct Presses([Gate; COUNT]);

impl Presses {
    /// The preset asked for this tick: the last to fire where several did, and the later in the
    /// list where two fired at one moment.
    pub fn fired(&mut self, id: NodeId, ctx: &TickContext<'_>) -> Option<usize> {
        let mut latest: Option<(f32, usize)> = None;
        for (i, (key, gate)) in KEYS.into_iter().zip(&mut self.0).enumerate() {
            if let Some(at) = ctx.last_down(id, key, gate)
                && latest.is_none_or(|(best, _)| at >= best)
            {
                latest = Some((at, i));
            }
        }
        latest.map(|(_, i)| i)
    }
}
