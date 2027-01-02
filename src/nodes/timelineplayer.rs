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

/// The keys which timeline it plays, and which event row of it it jumps in, are held under.
pub const TIMELINE: &str = "timeline";
pub const LANE: &str = "lane";

/// The heading what jumps folds under: closed on a new node. `events` is the key of the tick that hides
/// a node's event ports.
const EVENTS: OptionDef = OptionDef::heading("jumps", "Events", false, OptionKind::Presentation);

/// A button for each of its row's events from 1 to 9, by the event's
/// [number](crate::timeline::hits::Hit::number). It says the event's name.
const TO: [&str; 9] = [
    "event1", "event2", "event3", "event4", "event5", "event6", "event7", "event8", "event9",
];

/// The event that Go goes to, by its number.
const NUMBER: &str = "number";

/// How long after an event Previous still goes to the one before it, in seconds: that one has only
/// just begun to play.
const GRACE: f64 = 0.3;

/// The number of the event a button goes to. None for any other input.
pub fn event_of(key: &str) -> Option<u32> {
    let at = TO.iter().position(|to| *to == key)?;
    Some(at as u32 + 1)
}

pub static DEF: NodeDef = NodeDef {
    slug: "timelineplayer",
    category: Category::Control,
    icon: "⏯",
    label: "Timeline",
    tooltip: "Plays a timeline by events: a pad, a beat, or the end of another timeline. Goes to \
              the events of one of its rows: the next, the one before, or one by its number. Cable \
              its Seconds into a gear's Clock In and the gear runs with the \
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
        press("next", "Next"),
        press("previous", "Previous"),
        InputDef {
            key: NUMBER,
            label: "Number",
            ty: UniformNumber,
            control: Control::num(1.0, 1.0, 99.0, 1.0, ""),
        },
        press("go", "Go to Number"),
        press(TO[0], "Event 1"),
        press(TO[1], "Event 2"),
        press(TO[2], "Event 3"),
        press(TO[3], "Event 4"),
        press(TO[4], "Event 5"),
        press(TO[5], "Event 6"),
        press(TO[6], "Event 7"),
        press(TO[7], "Event 8"),
        press(TO[8], "Event 9"),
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
    options: &[EVENTS],
    row_headings: &[EVENTS.key],
    groups: &[Group {
        heading: EVENTS.key,
        rows: &[
            "next", "previous", NUMBER, "go", TO[0], TO[1], TO[2], TO[3], TO[4], TO[5], TO[6],
            TO[7], TO[8],
        ],
    }],
    values: &[
        ValueDef {
            key: TIMELINE,
            label: "Timeline",
            kind: ValueKind::Cue,
        },
        ValueDef {
            key: LANE,
            label: "Events",
            kind: ValueKind::Lane,
        },
    ],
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
    next: Gate,
    previous: Gate,
    go: Gate,
    events: [Gate; TO.len()],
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
        let next = ctx.last_down(id, "next", &mut self.next);
        let previous = ctx.last_down(id, "previous", &mut self.previous);
        let go = ctx.last_down(id, "go", &mut self.go);
        let event = ctx.last_of(id, &TO, &mut self.events);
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
        let (now, playing) = (ctx.cue().head.at, ctx.cue().head.playing);
        let row = ctx.lane_of(id);
        // One with a number no event has goes nowhere.
        let numbered = |number: u32| row.and_then(|row| Some(row.numbered(number)?.at));
        let event = event.map(|(at, i)| (at, numbered(i as u32 + 1)));
        let number = numbered(ctx.input(id, NUMBER).round().max(0.0) as u32);
        // Where it goes round, so does the next of its events.
        let first = || row?.hits().iter().map(|hit| hit.at).find(|at| *at >= from);
        let last = || row?.before(to);
        let round = |at: Option<f64>| at.filter(|at| timeline.looping && (from..to).contains(at));
        let after = row.and_then(|row| row.after(now));
        let after = after.filter(|at| !timeline.looping || *at < to);
        let after = after.or_else(|| round(first()));
        let since = if playing { now - GRACE } else { now };
        let before = row.and_then(|row| row.before(since));
        let before = before.filter(|at| !timeline.looping || *at >= from);
        let before = before.or_else(|| round(last()));
        let mut asked = [
            (restart, Some(from), Some(Command::Play)),
            (jump, Some(there), None),
            (next, after, None),
            (previous, before, None),
            (go, number, None),
            (event.map(|e| e.0), event.and_then(|e| e.1), None),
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
