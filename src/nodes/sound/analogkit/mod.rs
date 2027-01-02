// SPDX-License-Identifier: AGPL-3.0-or-later

//! Analog Kit: the drum machine of 1980 whose drums are all circuits, with a bar of sixteen steps to
//! play them by.
//!
//! **Nothing in it is a recording**: [`circuits`] works out each of the sixteen drums from the parts
//! that made it, and says which figures are published. The machine had one circuit for a tom and the
//! conga beside it, for the rim shot and the claves and for the clap and the maracas, and a switch
//! between. Here each is a drum of its own.
//!
//! **What belongs to one drum has no port.** Its Level, Tune, Decay and the rest are hidden controls,
//! drawn on the face ([`Region::AnalogKit`]), so they are saved, undone and bound to MIDI as any.
//! **What a cable moves is the whole machine's**: Level, Pitch and Decay are over every drum's own, and
//! a list there gives item 3 to drum 3.
//!
//! **The pattern plays the drums' own inputs.** A tick that comes to a step fires what is lit on it
//! at those inputs, as a cable into them would, so a drum is played the same way whoever plays it, and a
//! sequencer, a hand and the pattern may all do it at once.
//!
//! **A step is where the Step Sequencer has it**: Time is in bars, read by a [`Clock`], and Swing
//! moves every second step later. A hit has no length, so a step a jump lands on is played and
//! there is nothing to let go of. On a clock that runs back a step is played as it is entered from
//! its end, as there.

pub mod circuits;
pub mod patterns;
mod voice;

use super::{Role, knob, moved};
use crate::audio::engine::unit;
use crate::graph::PortType::{Action, SoundNumber};
use crate::graph::{Node, NodeId, Value};
use crate::nodes::action::{Edge, Gate, Holds};
use crate::nodes::cpu::Pad;
use crate::nodes::phasor::REACH;
use crate::nodes::sequencer::{self, Clock, STEPS_A_BAR, Went};
use crate::nodes::{
    Category, Choices, Control, CpuDef, CpuNode, Family, Group, InputDef, NodeDef, OptionDef,
    OptionKind, OutputDef, OutputKind, Region, TickContext, Timing, ValueDef, ValueKind, timing,
};
use circuits::DRUMS;

/// The value the pattern is kept under: the accents, and then a lane a drum.
pub const PATTERN: &str = "pattern";
pub const LANES: usize = DRUMS + 1;
pub const STEPS: usize = STEPS_A_BAR as usize;

/// Whether the pattern plays.
pub const PLAYS: &str = "plays";

/// While this is down, what is hit is hit harder, and how much.
pub const ACCENT: &str = "accent";
pub const AMOUNT: &str = "accentAmount";

/// Where between two steps the one between them is, in hundredths.
pub const SWING: &str = "swing";
const STRAIGHT: f32 = 50.0;

/// The numbers every drum has, by their places in [`Keys::numbers`].
pub const LEVEL: usize = 0;
pub const TUNE: usize = 1;
pub const DECAY: usize = 2;
pub const NUMBERS: usize = 3;

/// The names of what one drum has.
pub struct Keys {
    pub play: &'static str,
    pub label: &'static str,
    pub out: &'static str,
    pub numbers: [&'static str; NUMBERS],
    pub tone: Option<&'static str>,
    pub snappy: Option<&'static str>,
}

pub const OUTS: Choices = &[("mix", "Mix"), ("a", "A"), ("b", "B"), ("c", "C")];

/// The heading over the drums' own inputs, whose buttons are on the face.
const PLAYED: OptionDef =
    OptionDef::heading("drums", "Drum Inputs", false, OptionKind::Presentation);

const fn press(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: Action,
        // Its button is on the face.
        control: Control::None,
    }
}

const fn sound(key: &'static str, label: &'static str) -> OutputDef {
    OutputDef {
        key,
        label,
        ty: SoundNumber,
        kind: OutputKind::Sound,
        ..OutputDef::EMPTY
    }
}

macro_rules! drums {
    ($($key:literal $label:literal $level:literal $decay:literal $tone:expr, $snappy:expr;)*) => {
        /// Every drum's names, in the order of [`circuits`].
        pub static KEYS: [Keys; DRUMS] = [$(Keys {
            play: $key,
            label: $label,
            out: concat!($key, "Out"),
            numbers: [concat!($key, "Level"), concat!($key, "Tune"), concat!($key, "Decay")],
            tone: $tone,
            snappy: $snappy,
        }),*];

        const OWN: &[InputDef] = &[
            $(
                knob(concat!($key, "Level"), "Level", Control::num($level, 0.0, 1.0, 0.01, "")),
                knob(concat!($key, "Tune"), "Tune", Control::num(0.0, -24.0, 24.0, 0.1, "st")),
                knob(concat!($key, "Decay"), "Decay", Control::num_log($decay, 0.005, 5.0, 0.001, "s")),
            )*
            knob("bassTone", "Tone", Control::num(0.5, 0.0, 1.0, 0.01, "")),
            knob("snareTone", "Tone", Control::num(0.5, 0.0, 1.0, 0.01, "")),
            knob("snareSnappy", "Snappy", Control::num(0.5, 0.0, 1.0, 0.01, "")),
            knob("cymbalTone", "Tone", Control::num(0.5, 0.0, 1.0, 0.01, "")),
        ];

        const TIMING: Timing = Timing::repeating(0.5, |node| Some(bars(node)));

        pub static DEF: NodeDef = NodeDef {
            slug: "analogkit",
            category: Category::Sound,
            family: Some(Family::Instruments),
            icon: "💓",
            label: "Analog Kit",
            tooltip: "A drum machine from the days of analog circuits, with a bar of sixteen steps on \
                      it. Click a cell to light it. Click a drum's name to hear it and to set it \
                      below. A cable plays a drum too: unfold Drum Inputs. The closed hat shuts the \
                      open one. Out takes a drum out of the mix to an output of its own. Speed 1 is \
                      120 beats a minute, or cable a Master Gear a bar long into Time.",
            inputs: timing::inputs![
                TIMING;
                knob(SWING, "Swing", Control::num(STRAIGHT, STRAIGHT, 75.0, 1.0, "%")),
                knob(AMOUNT, "Accent Amount", Control::num(0.5, 0.0, 1.0, 0.01, "")),
                moved("level", "Level", Control::num(0.5, 0.0, 1.0, 0.01, "")),
                moved("pitch", "Pitch", Control::num(0.0, -24.0, 24.0, 1.0, "st")),
                knob("decay", "Decay", Control::num_log(1.0, 0.05, 4.0, 0.01, "x")),
                knob("drive", "Drive", Control::num(0.0, 0.0, 1.0, 0.01, "")),
                press(ACCENT, "Accent"),
                $(press($key, $label),)*
            ],
            hidden: OWN,
            timing: Some(TIMING),
            options: timing::options![
                PLAYED,
                OptionDef {
                    key: PLAYS,
                    label: "Pattern",
                    default: crate::nodes::ON,
                    choices: &[(crate::nodes::ON, "Play"), (crate::nodes::OFF, "Stop")],
                    kind: OptionKind::Runtime,
                    in_region: true,
                    ..OptionDef::EMPTY
                },
                $(OptionDef {
                    key: concat!($key, "Out"),
                    label: concat!($label, " Out"),
                    default: "mix",
                    choices: OUTS,
                    kind: OptionKind::Runtime,
                    in_region: true,
                    ..OptionDef::EMPTY
                },)*
            ],
            row_headings: &[timing::HEADING.key, PLAYED.key],
            groups: &[Group {
                heading: PLAYED.key,
                rows: &[ACCENT, $($key),*],
            }],
            outputs: &[
                sound("sound", "Mix"),
                sound("a", "A"),
                sound("b", "B"),
                sound("c", "C"),
            ],
            values: &[ValueDef {
                key: PATTERN,
                label: "Pattern",
                kind: ValueKind::Cells {
                    lanes: LANES as u8,
                    steps: STEPS as u8,
                },
            }],
            regions: &[Region::AnalogKit],
            cpu: Some(CpuDef {
                create: || Box::new(Machine::default()),
                integrates: true,
                live: false,
            }),
            sound: Some(Role::Adds(|s| unit(voice::AnalogKit::new(s)))),
            ..NodeDef::EMPTY
        };
    };
}
drums! {
    "bass" "Bass Drum" 0.9 0.3 Some("bassTone"), None;
    "snare" "Snare Drum" 0.8 0.06 Some("snareTone"), Some("snareSnappy");
    "lowTom" "Low Tom" 0.7 0.2 None, None;
    "midTom" "Mid Tom" 0.7 0.13 None, None;
    "highTom" "High Tom" 0.7 0.1 None, None;
    "lowConga" "Low Conga" 0.6 0.18 None, None;
    "midConga" "Mid Conga" 0.6 0.1 None, None;
    "highConga" "High Conga" 0.6 0.08 None, None;
    "rim" "Rim Shot" 0.6 0.01 None, None;
    "claves" "Claves" 0.5 0.025 None, None;
    "clap" "Hand Clap" 0.9 0.1 None, None;
    "maracas" "Maracas" 0.4 0.03 None, None;
    "cowbell" "Cowbell" 0.45 0.08 None, None;
    "cymbal" "Cymbal" 0.5 0.8 Some("cymbalTone"), None;
    "openHat" "Open Hat" 0.45 0.45 None, None;
    "closedHat" "Closed Hat" 0.45 0.05 None, None;
}

/// The output a drum is heard on, by what its Out says.
pub fn heard_on(out: &str) -> &'static str {
    match out {
        "a" => "a",
        "b" => "b",
        "c" => "c",
        _ => "sound",
    }
}

/// What a new one plays.
pub fn first() -> Value {
    patterns::value(0)
}

/// One lane as a bit a step.
fn mask(pattern: Option<&Value>, lane: usize) -> u16 {
    let lit = |step: &usize| pattern.is_some_and(|p| p.lit(lane, *step));
    (0..STEPS)
        .filter(lit)
        .fold(0, |mask, step| mask | 1 << step)
}

/// How many bars it comes back in: the least shift every lane repeats at, which is two steps at the
/// least where every second one is late.
fn bars(node: &Node) -> f64 {
    let pattern = node.values.get(PATTERN);
    let plays = node.option(PLAYS) == crate::nodes::ON;
    let lanes = (0..LANES).filter(|_| plays);
    let lanes = lanes.map(|lane| (u64::from(mask(pattern, lane)), STEPS as u32));
    let is_straight = timing::known(node, SWING) == Some(STRAIGHT);
    let swings = (!is_straight).then_some((0b01, 2));
    sequencer::bars(lanes.chain(swings))
}

/// Where step `step` is, in steps, with every second one at `swing` of the two.
pub fn place(step: i64, swing: f64) -> f64 {
    let even = step - step.rem_euclid(2);
    even as f64 + if even == step { 0.0 } else { 2.0 * swing }
}

/// How long a drum is lit after a hit, in seconds.
const LIT: f64 = 0.15;

/// A moment that falls on a sample is on it, however it was rounded: a twentieth of one, in seconds.
const NUDGE: f32 = 1e-6;

/// The half that walks the pattern, and knows when each drum was hit.
#[derive(Default)]
struct Machine {
    clock: Clock,
    hands: [Gate; DRUMS],
    hits: [Option<f64>; DRUMS],
    /// What is cabled into Accent and is down.
    accents: Holds,
    /// The pattern has Accent down.
    is_accented: bool,
    /// The step it last played or came to, and whether it was going back.
    step: Option<(i64, bool)>,
    /// It was put between two steps, and the one it is in is still to be played.
    has_landed: bool,
    /// It was put on a step, which it played, and has not moved since.
    stands: bool,
    now: f64,
}

/// What the pattern has on each step: a bit a lane.
type Columns = [u32; STEPS];

impl Machine {
    /// Come to a step, `at` seconds into the tick.
    fn play(
        &mut self,
        id: NodeId,
        ctx: &mut TickContext<'_>,
        columns: &Columns,
        (step, is_back): (i64, bool),
        at: f32,
    ) {
        // Swing that is turned past where it is does not play a step twice.
        if self.step.replace((step, is_back)) == Some((step, is_back)) {
            return;
        }
        let lit = columns[step.rem_euclid(STEPS as i64) as usize];
        self.accent(id, ctx, lit & 1 == 1, at);
        for (drum, keys) in KEYS.iter().enumerate() {
            if lit >> (drum + 1) & 1 == 1 {
                ctx.fire_at(id, keys.play, Edge::Down, at);
                self.hits[drum] = Some(self.now);
            }
        }
    }

    /// Put Accent down for a step, or let go of it where nothing else has it down.
    fn accent(&mut self, id: NodeId, ctx: &mut TickContext<'_>, on: bool, at: f32) {
        if on {
            ctx.fire_at(id, ACCENT, Edge::Down, at);
        } else if self.is_accented && !self.accents.is_held() && !ctx.pressed(id, ACCENT) {
            ctx.fire_at(id, ACCENT, Edge::Up, at);
        }
        self.is_accented = on;
    }

    /// It was put `at` this many steps.
    fn land(
        &mut self,
        id: NodeId,
        ctx: &mut TickContext<'_>,
        columns: &Columns,
        at: f64,
        swing: f64,
    ) {
        self.step = None;
        let near = at.round() as i64;
        let on = (near - 1..=near + 1).find(|step| (place(*step, swing) - at).abs() <= REACH);
        let on = on.filter(|_| Clock::is_driven(id, ctx));
        (self.has_landed, self.stands) = (on.is_none(), on.is_some());
        match on {
            Some(step) => self.play(id, ctx, columns, (step, false), 0.0),
            None => self.accent(id, ctx, false, 0.0),
        }
    }

    /// It went from one place to another over the tick, in steps. A step at the very end of it is the
    /// next tick's.
    fn go(
        &mut self,
        id: NodeId,
        ctx: &mut TickContext<'_>,
        columns: &Columns,
        (from, to): (f64, f64),
        swing: f64,
    ) {
        let (stands, landed) = (
            std::mem::take(&mut self.stands),
            std::mem::take(&mut self.has_landed),
        );
        let is_back = to < from;
        // A step is entered where it begins, or going back where the next one does.
        let edge = |step: i64| place(if is_back { step + 1 } else { step }, swing);
        // How far into the tick's way that is, in steps.
        let into = |step: i64| {
            let off = edge(step) - from;
            if is_back { -off } else { off }
        };
        let long = (to - from).abs();
        let dt = ctx.dt;
        let (low, high) = (
            from.min(to).floor() as i64 - 3,
            from.max(to).ceil() as i64 + 3,
        );
        for i in 0..=high - low {
            let step = if is_back { high - i } else { low + i };
            let into = into(step);
            let is_here = into >= -REACH && into < long - REACH && !(stands && into <= REACH);
            // Where it was put no further past a step than it moves, that one is played late.
            let next = if is_back { step - 1 } else { step + 1 };
            let gone = if is_back {
                from - edge(next)
            } else {
                edge(next) - from
            };
            let is_in = landed && into < -REACH && -into <= long + REACH && gone > REACH;
            if is_here || is_in {
                let at = (into / long).clamp(0.0, 1.0) as f32 * dt + NUDGE;
                self.play(id, ctx, columns, (step, is_back), at);
            }
        }
    }
}

impl CpuNode for Machine {
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// The step it is on, for the face to light.
    fn playhead(&self) -> Option<f32> {
        let (step, _) = self.step?;
        Some(step.rem_euclid(STEPS as i64) as f32)
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        self.now = ctx.elapsed;
        for (drum, keys) in KEYS.iter().enumerate() {
            if ctx.downs(id, keys.play, &mut self.hands[drum]) > 0 {
                self.hits[drum] = Some(self.now);
            }
        }
        ctx.drop_gone(id, ACCENT, &mut self.accents);
        for (from, event) in ctx.edges_from(id, ACCENT) {
            self.accents.hear(from, event);
        }
        let pattern = ctx.value(id, PATTERN);
        let mut columns = [0; STEPS];
        if ctx.option(id, PLAYS) == crate::nodes::ON {
            for lane in 0..LANES {
                let mask = mask(pattern, lane);
                for (step, column) in columns.iter_mut().enumerate() {
                    *column |= u32::from(mask >> step & 1) << lane;
                }
            }
        }
        let swing = ctx.input(id, SWING).clamp(50.0, 75.0) / 100.0;
        match self.clock.read(id, ctx, STEPS as f64) {
            Went::First(at) | Went::Jumped(at) => self.land(id, ctx, &columns, at, swing),
            Went::Stood(_) => {}
            Went::Moved(from, to) => self.go(id, ctx, &columns, (from, to), swing),
        }
    }

    fn pads(&self) -> Option<Vec<Pad>> {
        let lit = |hit: f64| (1.0 - (self.now - hit) / LIT).clamp(0.0, 1.0) as f32;
        let pads = self.hits.iter().map(|hit| Pad {
            sample: None,
            lit: hit.map_or(0.0, lit),
            place: None,
        });
        Some(pads.collect())
    }
}

#[cfg(test)]
mod tests;
