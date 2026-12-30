// SPDX-License-Identifier: AGPL-3.0-or-later

//! Recording into the rows of a timeline, from the tick's side: what an armed row lets through, and
//! the roll, which is a timeline playing while what comes to its armed rows is written down
//! ([`crate::audio::taking`]).
//!
//! **A row is armed where what goes into it is awake** (`app::link`), so nothing here is told which
//! are. An armed row lets its input through and its own clips are silent, but for the clips ahead of
//! where a roll begins to record, which lead up to it. It lets nothing through that is
//! heard already some other way ([`Synth::is_heard`]), and no microphone unless its *Hear the
//! microphone* is on, since the speakers would go back into it.
//!
//! **A roll plays on whatever the timeline would do**: past its end, and through a loop or a range,
//! until it has recorded what it was asked for or something stops or moves the timeline. The editor
//! puts what came of it on the rows ([`TakeEnd`]).

use super::sound::Rolling;
use super::{Synth, heads};
use crate::audio::ear;
use crate::audio::engine::SECOND;
use crate::audio::taking::{Taken, Taking, Want};
use crate::graph::{Graph, NodeId};
use crate::nodes::rowinput::{self, HEAR, LEFT};
use crate::nodes::sound::{Role, soundout};
use crate::timeline::tag::Of;
use crate::timeline::wave::Wave;
use crate::timeline::{Frames, RowId, Timeline};
use crate::transport::Command;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// How long before the mark a roll begins that is told to begin at one, in seconds.
pub const BEFORE: f64 = 2.0;

/// How long it goes on past the last mark, in seconds: what is played live is still on its way.
const AFTER: f64 = 0.5;

/// What the editor asks for.
#[derive(Debug, Clone)]
pub struct RollRequest {
    pub timeline: NodeId,
    /// Its number, by which the editor knows its end.
    pub seq: u64,
    /// The frames to record, where the timeline has marks. Without, from the playhead until it is
    /// stopped.
    pub range: Option<(Frames, Frames)>,
    pub wants: Vec<Want>,
}

/// A roll, for the editor to draw.
#[derive(Debug, Clone)]
pub struct RollProgress {
    pub timeline: NodeId,
    pub seq: u64,
    /// The frame it records from.
    pub from: Frames,
    /// The frame it records to, where it was asked for one.
    pub to: Option<Frames>,
    /// It has come that far.
    pub records: bool,
    /// The wave of what each row has so far.
    pub waves: Vec<(NodeId, Arc<Mutex<Wave>>)>,
    /// The rows no more is written of, and why.
    pub faults: Vec<(NodeId, String)>,
}

/// How a roll ended.
#[derive(Debug, Clone, PartialEq)]
pub struct TakeEnd {
    pub timeline: NodeId,
    pub seq: u64,
    pub range: (Frames, Option<Frames>),
    pub taken: Vec<Taken>,
}

/// What a tick keeps of the rows that are armed.
#[derive(Default)]
pub(super) struct Takes {
    roll: Option<Roll>,
    /// The inputs of rows that are let through.
    pub heard: HashSet<NodeId>,
}

struct Roll {
    timeline: NodeId,
    seq: u64,
    from: Frames,
    to: Option<Frames>,
    taking: Taking,
    rolling: Rolling,
    /// It is over, and what came of it is on its way.
    ending: bool,
}

impl Synth {
    pub(super) fn start_roll(&mut self, request: RollRequest) {
        let RollRequest {
            timeline: id,
            seq,
            range,
            wants,
        } = request;
        let timeline = self.graph.get(id).and_then(|n| n.timeline());
        let fps = timeline.map(|t| t.fps);
        let (Some(fps), None, None) = (fps, &self.takes.roll, &self.offline) else {
            self.events.taken.push(TakeEnd {
                timeline: id,
                seq,
                range: (0, None),
                taken: Vec::new(),
            });
            return;
        };
        let head = self.heads.head(id, &self.transport);
        let begins = range.map(|(from, _)| fps.seconds(from));
        let (from, at) = match (range, begins) {
            // From where it is, where that is before the mark.
            (Some((from, _)), Some(begins)) if head.at < begins => (from, head.at),
            (Some((from, _)), Some(begins)) => (from, (begins - BEFORE).max(0.0)),
            // One that plays goes on, and the take begins on its next frame.
            _ if head.playing => (fps.frames(head.at).ceil() as Frames, head.at),
            _ => {
                let from = fps.frame(head.at);
                (from, fps.seconds(from))
            }
        };
        let first = sample(fps.seconds(from));
        let ears = wants.iter().filter(|want| want.live);
        let ears = ears.flat_map(|want| rowinput::ears(&self.graph, want.node));
        let ears: HashSet<_> = ears.collect();
        let taking = Taking::start(first, wants);
        let rolling = Rolling {
            tap: taking.tap(),
            timeline: id,
            lead: 0,
            ears: ears.into_iter().map(ear::of).collect(),
        };
        self.heads.record(id, at, &mut self.transport);
        self.takes.roll = Some(Roll {
            timeline: id,
            seq,
            from,
            to: range.map(|(_, to)| to),
            taking,
            rolling,
            ending: false,
        });
    }

    /// Stop it, and leave the timeline where it is.
    pub(super) fn end_roll(&mut self) {
        if let Some(roll) = self.takes.roll.as_ref().filter(|roll| !roll.ending) {
            self.head_command(roll.timeline, Command::Pause);
        }
    }

    /// Once the timelines have moved: where the roll is, and whether it is over.
    pub(super) fn follow_roll(&mut self) {
        let Some(mut roll) = self.takes.roll.take() else {
            return;
        };
        let id = roll.timeline;
        if !roll.ending {
            let timeline = self.graph.get(id).and_then(|n| n.timeline());
            let head = self.heads.head(id, &self.transport);
            let mut stopped = self.heads.rolled.take();
            let done = timeline.zip(roll.to).is_some_and(|(timeline, to)| {
                stopped.is_none() && head.at >= timeline.fps.seconds(to) + AFTER
            });
            if done || timeline.is_none() || self.offline.is_some() || !self.transport.playing() {
                self.head_command(id, Command::Pause);
                stopped = stopped.or(self.heads.rolled.take()).or(Some(head.at));
            }
            if let Some(at) = stopped {
                roll.taking.stop(sample(at));
                roll.ending = true;
            } else {
                roll.rolling.lead = heads::lead(head.at, self.clock.elapsed());
            }
        }
        if let Some(taken) = roll.taking.done() {
            self.events.taken.push(TakeEnd {
                timeline: id,
                seq: roll.seq,
                range: (roll.from, roll.to),
                taken,
            });
            self.sound.rolling = None;
            return;
        }
        self.sound.rolling = Some(roll.rolling.clone());
        self.takes.roll = Some(roll);
    }

    pub(super) fn roll_progress(&self) -> Option<RollProgress> {
        let roll = self.takes.roll.as_ref()?;
        let timeline = self.graph.get(roll.timeline).and_then(|n| n.timeline())?;
        let at = self.heads.head(roll.timeline, &self.transport).at;
        Some(RollProgress {
            timeline: roll.timeline,
            seq: roll.seq,
            from: roll.from,
            to: roll.to,
            records: at >= timeline.fps.seconds(roll.from),
            waves: roll.taking.waves().to_vec(),
            faults: (roll.taking.faults())
                .map(|(node, why)| (node, why.to_owned()))
                .collect(),
        })
    }

    /// The inputs that are armed, each with its timeline and its row.
    fn armed(&self) -> impl Iterator<Item = (NodeId, NodeId, RowId)> {
        let awake = self.graph.iter().filter(|(id, _)| self.awake.contains(id));
        awake.filter_map(|(id, node)| {
            let row = node.records()?;
            Some((id, self.graph.timeline_of(id)?.0, row))
        })
    }

    /// The rows of a timeline whose own clips are silent, `at` this second of it.
    pub(super) fn hushed(&self, id: NodeId, timeline: &Timeline, at: f64) -> Vec<RowId> {
        if self.offline.is_some() {
            return Vec::new();
        }
        let roll = self.takes.roll.as_ref();
        let roll = roll.filter(|roll| roll.timeline == id);
        let leads = roll.is_some_and(|roll| {
            let to = roll.to.map(|to| timeline.fps.seconds(to));
            at < timeline.fps.seconds(roll.from) || to.is_some_and(|to| at >= to)
        });
        let armed = self.armed().filter(|(_, on, _)| *on == id && !leads);
        armed.map(|(_, _, row)| row).collect()
    }

    /// Ahead of a tick: which inputs are let through to the speakers.
    pub(super) fn hear_rows(&mut self) {
        let mut heard = HashSet::new();
        if self.offline.is_none() {
            for (input, timeline, _) in self.armed() {
                let ears = rowinput::ears(&self.graph, input);
                let live = ears.iter().any(|whose| ear::of(*whose).is_live());
                let node = self.graph.get(input);
                let lets = !live || node.is_some_and(|n| n.option(HEAR) != crate::nodes::OFF);
                if lets && !self.is_heard(&self.graph, input, timeline) {
                    heard.insert(input);
                }
            }
        }
        if heard != self.takes.heard {
            self.takes.heard = heard;
            self.sound.look_again();
        }
    }

    /// Whether what goes into a row is on the speakers without it: a Sound Out that is, an input with
    /// its Monitor up, or a row that is on.
    fn is_heard(&self, graph: &Graph, input: NodeId, on: NodeId) -> bool {
        let left = crate::graph::PortRef::new(input, LEFT);
        let Some((from, node)) = graph
            .source_of(left)
            .and_then(|from| Some((from.node, graph.get(from.node)?)))
        else {
            return false;
        };
        if node.tag().is_some() {
            let Some((timeline, held)) = graph.timeline_of(from) else {
                return false;
            };
            let (Some(Of::Row(row)), true) = (node.tag(), timeline == on) else {
                return false;
            };
            let hushed = self.armed().any(|(_, at, armed)| at == on && armed == *row);
            return !hushed && held.row(*row).is_some_and(|row| !row.off);
        }
        if matches!(node.def.sound, Some(Role::Ends(_))) {
            let speaks = node.option(soundout::SPEAKERS) != crate::nodes::OFF;
            let clip = graph.get(on).and_then(|n| n.timeline());
            return speaks || clip.is_some_and(|t| t.patches().contains(&from));
        }
        // What an input lets through by itself.
        match rowinput::own(node) {
            Some(rowinput::Own::Main) => self.main_input_choice.monitor > 0.0,
            Some(rowinput::Own::Monitor(key)) => {
                let key = crate::graph::PortRef::new(from, key);
                crate::nodes::cpu::number(graph, &self.uniforms, key) > 0.0
            }
            None => false,
        }
    }
}

/// The sample of a timeline this second of it begins on.
fn sample(seconds: f64) -> i64 {
    (seconds * SECOND).round() as i64
}
