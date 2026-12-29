// SPDX-License-Identifier: AGPL-3.0-or-later

//! silvia's Step Sequencer: four lanes of sixteen cells a hand clicks on and off, and a
//! playhead that walks across them as its Time says, every lit cell opening its lane for the
//! gate length.
//!
//! **The pattern is one of the node's own values**, a `ValueKind::Cells` — silvia's
//! `values.stepStates`, four arrays of sixteen booleans, written as four strings of `x`,
//! `.` and `-`, a cell tied to the one before it — so it is saved with the patch and a click on a
//! cell is one `SetValue`, one step back.
//! Where the playhead is, is a function of its Time; a new one stands still in Free mode, as
//! silvia's does, and plays with the show in Loop mode.
//!
//! **The clock is `nodes::sequencer`'s**, the one `euclideanrhythm` runs behind, and so is its
//! period: the least shift the lit cells repeat at, so four on the floor comes back every
//! quarter of a bar. Time and Offset in bars — a Master Gear a bar long cabled into Time is the tempo, with its Hold and Reset —
//! Step as an action row, Gate as a knob with a port where silvia draws an s-number in the
//! body, and four lanes out. The grid is
//! [`Region::Grid`](super::Region::Grid), drawn by `widgets::steps` with the cells Euclidean
//! Rhythm's figure is drawn in, under silvia's Clear.

use crate::graph::{NodeId, Value};
use crate::nodes::sequencer::{self, LANES, Play, Transport};
use crate::nodes::{Category, CpuDef, CpuNode, NodeDef, Region, TickContext, ValueDef, ValueKind};

/// The value the pattern is kept under.
pub const PATTERN: &str = "pattern";

/// silvia's sixteen steps a lane.
pub const STEPS: usize = 16;

pub static DEF: NodeDef = NodeDef {
    slug: "stepsequencer",
    category: Category::Control,
    icon: "🎹",
    label: "Step Sequencer",
    tooltip: "Multi-step sequencer with programmable patterns. Click a cell to light it, and Shift-click to tie it to the one before, so the two are one long note; Speed 1 walks the playhead across a bar every two seconds, or a Master Gear a bar long cabled into Time does, a bar a cycle.",
    inputs: sequencer::INPUTS,
    timing: Some(crate::nodes::Timing {
        period: |node| Some(bars(node)),
        ..sequencer::TIMING
    }),
    options: crate::nodes::timing::options![],
    row_headings: crate::nodes::timing::ROW_HEADINGS,
    outputs: sequencer::OUTPUTS,
    values: &[ValueDef {
        key: PATTERN,
        label: "Pattern",
        kind: ValueKind::Cells {
            lanes: LANES as u8,
            steps: STEPS as u8,
        },
    }],
    regions: &[Region::Grid],
    cpu: Some(CpuDef {
        create: || Box::new(StepSequencer::default()),
        integrates: true,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// The pattern as one bitmask a lane, bit `i` set where step `i` is lit.
pub fn masks(pattern: Option<&Value>) -> [u32; LANES] {
    masked(pattern, Value::lit)
}

/// The same of the cells that are tied to the one before them.
fn ties(pattern: Option<&Value>) -> [u32; LANES] {
    masked(pattern, Value::tied)
}

fn masked(pattern: Option<&Value>, is: fn(&Value, usize, usize) -> bool) -> [u32; LANES] {
    std::array::from_fn(|lane| {
        (0..STEPS)
            .filter(|&step| pattern.is_some_and(|p| is(p, lane, step)))
            .fold(0, |mask, step| mask | 1 << step)
    })
}

/// How many bars the pattern comes back in: the least shift every lane's sixteen cells repeat
/// at (`sequencer::bars`) — a bar for a pattern with no shorter repeat, a quarter of one for
/// four on the floor, a sixteenth for an empty grid.
fn bars(node: &crate::graph::Node) -> f64 {
    let pattern = node.values.get(PATTERN);
    let figures = masks(pattern).into_iter().chain(ties(pattern));
    sequencer::bars(figures.map(|mask| (u64::from(mask), STEPS as u32)))
}

#[derive(Default)]
struct StepSequencer {
    transport: Transport,
}

impl CpuNode for StepSequencer {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn debug(&self) -> Option<String> {
        Some(self.transport.debug())
    }

    /// Which column the grid lights: the absolute step, which the grid wraps to its sixteen.
    fn playhead(&self) -> Option<f32> {
        self.transport.playhead(STEPS as i64)
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let pattern = ctx.value(id, PATTERN);
        let (masks, ties) = (masks(pattern), ties(pattern));
        self.transport.tick(id, ctx, |lane, step| {
            let has = |mask: u32| mask >> step.rem_euclid(STEPS as i64) & 1 == 1;
            match (has(masks[lane]), has(ties[lane])) {
                (_, true) => Play::Tied,
                (true, false) => Play::Lit,
                (false, false) => Play::Rest,
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lane_reads_its_own_string_and_nothing_past_it() {
        let pattern = Value::Cells(vec!["x...x...x...x...".into(), "..x".into(), "?x-X".into()]);
        let m = masks(Some(&pattern));
        assert_eq!(m[0], 0b0001_0001_0001_0001, "four on the floor");
        assert_eq!(m[1], 0b100, "a short lane is unlit past its end");
        assert_eq!(m[2], 0b110, "`x` and `-` are lit");
        assert_eq!(ties(Some(&pattern)), [0, 0, 0b100, 0]);
        assert_eq!(m[3], 0, "a lane the value does not have is unlit");
        assert_eq!(masks(None), [0; LANES], "a new node's grid is empty");
    }

    #[test]
    fn a_grid_written_reads_back_the_same() {
        let written = Value::grid(LANES, STEPS, |lane, step| (lane + step) % 5 == 0);
        for lane in 0..LANES {
            for step in 0..STEPS {
                assert_eq!(written.lit(lane, step), (lane + step) % 5 == 0);
            }
        }
        assert_eq!(
            written.cells().map(|c| c[0].as_str()),
            Some("x....x....x....x")
        );
    }

    /// The pattern comes back at the least shift every lane repeats at: a bar where one lane
    /// has no shorter repeat, a quarter of one for four on the floor, half for a lane every
    /// other eighth beside it, and a sixteenth for an empty grid.
    #[test]
    fn the_pattern_comes_back_at_its_least_repeat() {
        let mut g = crate::graph::Graph::new();
        let id = crate::nodes::add_to_graph(&mut g, DEF.slug, emath::Pos2::ZERO).unwrap();
        let period = |g: &crate::graph::Graph| (DEF.timing.unwrap().period)(g.get(id).unwrap());
        assert_eq!(period(&g), Some(1.0 / 16.0), "an empty grid");
        let mut write = |lanes: [&str; 4]| {
            g.get_mut(id).unwrap().values.insert(
                PATTERN,
                Value::Cells(lanes.iter().map(|l| (*l).to_string()).collect()),
            );
            period(&g)
        };
        let floor = "x...x...x...x...";
        assert_eq!(write([floor, "..x...x...x...x.", floor, ""]), Some(0.25));
        assert_eq!(write([floor, "x.......x.......", "", ""]), Some(0.5));
        assert_eq!(write([floor, "", "", "x..x.x....x..x.."]), Some(1.0));
        assert_eq!(write(["xxxxxxxxxxxxxxxx", "", "", ""]), Some(1.0 / 16.0));
        assert_eq!(write(["x-x-x-x-x-x-x-x-", "", "", ""]), Some(0.125));
    }
}
