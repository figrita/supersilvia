// SPDX-License-Identifier: AGPL-3.0-or-later

//! A timeline, on a canvas: what plays, stops and moves it by an event, and what
//! says where it is.
//!
//! It holds which timeline that is ([`Value::Cue`](crate::graph::Value::Cue)) as a clip holds its
//! patch, by the node, and follows it to its copy the same way. Several may hold one timeline, and
//! one timeline's End into another's Play is the second after the first.
//!
//! **It works with its tab closed**, with everything that is cabled into it: what it plays may be out
//! in the show, and a pad that stopped answering because a tab was put away would be a fault nobody
//! could find.
//!
//! What it does lands on the next tick, and the moment within the tick it was asked is kept: a
//! Restart half way through one starts half a tick in. So two timelines end to end are as long as the
//! two.

use crate::graph::PortType::{Action, UniformNumber};
use crate::graph::{NodeId, WorkspaceId};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Edge, Gate, Group, InputDef, NodeDef, OptionDef,
    OptionKind, OutputDef, OutputKind, Region, TickContext, ValueDef, ValueKind,
};
use crate::transport::Command;

/// The key which timeline it plays is held under.
pub const TIMELINE: &str = "timeline";

/// The heading the marks' buttons fold under: closed on a new node.
const MARKS: OptionDef = OptionDef::heading("marks", "Marks", false, OptionKind::Presentation);

/// A button for each of a timeline's first nine marks, by the mark's
/// [number](crate::timeline::Mark::number). It says the mark's name.
const TO: [&str; 9] = [
    "mark1", "mark2", "mark3", "mark4", "mark5", "mark6", "mark7", "mark8", "mark9",
];

/// The number of the mark a button goes to. None for any other input.
pub fn mark_of(key: &str) -> Option<u32> {
    let at = TO.iter().position(|to| *to == key)?;
    Some(at as u32 + 1)
}

pub static DEF: NodeDef = NodeDef {
    slug: "timelineplayer",
    category: Category::Control,
    icon: "⏯",
    label: "Timeline",
    tooltip: "Plays a timeline by events: a pad, a beat, or the end of another timeline. Goes to \
              its marks. Cable its Seconds into a gear's Clock In and the gear runs with the \
              timeline. Works with its tab closed.",
    inputs: &[
        press("play", "Play"),
        press("pause", "Pause"),
        press("restart", "Restart"),
        press("jump", "Jump"),
        InputDef {
            key: "to",
            label: "Jump To",
            ty: UniformNumber,
            control: Control::num(0.0, 0.0, 1.0, 0.001, ""),
        },
        press(TO[0], "Mark 1"),
        press(TO[1], "Mark 2"),
        press(TO[2], "Mark 3"),
        press(TO[3], "Mark 4"),
        press(TO[4], "Mark 5"),
        press(TO[5], "Mark 6"),
        press(TO[6], "Mark 7"),
        press(TO[7], "Mark 8"),
        press(TO[8], "Mark 9"),
    ],
    outputs: &[
        OutputDef {
            key: "position",
            label: "Position",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "seconds",
            label: "Seconds",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "end",
            label: "End",
            ty: Action,
            kind: OutputKind::Action,
            ..OutputDef::EMPTY
        },
    ],
    options: &[MARKS],
    row_headings: &[MARKS.key],
    groups: &[Group {
        heading: MARKS.key,
        rows: &TO,
    }],
    values: &[ValueDef {
        key: TIMELINE,
        label: "Timeline",
        kind: ValueKind::Cue,
    }],
    regions: &[Region::Status],
    cpu: Some(CpuDef {
        create: || Box::new(Player::default()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

const fn press(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: Action,
        control: Control::Press,
    }
}

#[derive(Default)]
struct Player {
    play: Gate,
    pause: Gate,
    restart: Gate,
    jump: Gate,
    marks: [Gate; TO.len()],
    /// End went down on the last tick, and comes up on this one.
    down: bool,
    /// The timeline it had on the last tick, and where that was.
    was: Option<(NodeId, f64)>,
    says: String,
}

impl CpuNode for Player {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn status(&self) -> Option<String> {
        Some(self.says.clone())
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let play = ctx.last_down(id, "play", &mut self.play);
        let pause = ctx.last_down(id, "pause", &mut self.pause);
        let restart = ctx.last_down(id, "restart", &mut self.restart);
        let jump = ctx.last_down(id, "jump", &mut self.jump);
        let mark = ctx.last_of(id, &TO, &mut self.marks);
        if std::mem::take(&mut self.down) {
            ctx.fire(id, "end", Edge::Up);
        }
        let held = ctx.cued_by(id).map(|(of, timeline)| (of, timeline.clone()));
        let Some((of, timeline)) = held else {
            "No timeline".clone_into(&mut self.says);
            ctx.publish(id, "position", 0.0);
            ctx.publish(id, "seconds", 0.0);
            if self.was.take().is_some() {
                jumped(id, ctx);
            }
            return;
        };
        let (first, last) = timeline.plays();
        let (from, to) = (timeline.fps.seconds(first), timeline.fps.seconds(last));
        let long = to - from;

        // By the moment each was asked in, and where that is one, a Pause has the last word.
        let there = from + ctx.input(id, "to").clamp(0.0, 1.0) * long;
        // One with a number no mark has goes nowhere.
        let mark = mark.and_then(|(at, i)| {
            let mark = timeline.mark(i as u32 + 1)?;
            Some((at, timeline.fps.seconds(mark.at)))
        });
        let mut asked = [
            (restart, Some(from), Some(Command::Play)),
            (jump, Some(there), None),
            (mark.map(|m| m.0), mark.map(|m| m.1), None),
            (play, None, Some(Command::Play)),
            (pause, None, Some(Command::Pause)),
        ];
        asked.sort_by(|a, b| a.0.unwrap_or(0.0).total_cmp(&b.0.unwrap_or(0.0)));
        for (at, seek, then) in asked {
            let Some(at) = at else { continue };
            for command in seek.map(Command::Seek).into_iter().chain(then) {
                ctx.command(of, command, at);
            }
        }

        let cue = ctx.cue();
        let (at, playing, ended) = (cue.head.at, cue.head.playing, cue.ended());
        // Put somewhere, or round to its start again, rather than played to where it is.
        let played = !cue.spans.is_empty() && !cue.spans.iter().any(|span| span.lands);
        let same = self.was.is_some_and(|(was, _)| was == of);
        let stood = self.was.is_some_and(|(_, was)| was == at);
        self.was = Some((of, at));
        if !same || !(played || stood) {
            jumped(id, ctx);
        }
        let position = if long > 0.0 { (at - from) / long } else { 0.0 };
        ctx.publish(id, "position", position.clamp(0.0, 1.0));
        ctx.publish(id, "seconds", at);
        if let Some(at) = ended {
            ctx.fire_at(id, "end", Edge::Down, at as f32);
            self.down = true;
        }
        self.says = format!(
            "{} / {} · {}",
            clock(at - from),
            clock(long),
            if playing { "playing" } else { "stopped" },
        );
    }
}

/// Say that where the timeline is was put there on this tick: [`TickContext::jump`].
fn jumped(id: NodeId, ctx: &mut TickContext<'_>) {
    for port in ["position", "seconds"] {
        ctx.jump(id, port);
    }
}

fn clock(seconds: f64) -> String {
    super::video::clock(std::time::Duration::from_secs_f64(seconds.max(0.0)))
}

/// The timelines there are to pick from, by the names of their workspaces.
pub fn timelines(graph: &crate::graph::Graph) -> Vec<(NodeId, WorkspaceId, &str)> {
    let all = graph.workspaces().iter();
    all.filter_map(|w| Some((graph.timeline_on(w.id)?.0, w.id, w.name.as_str())))
        .collect()
}
