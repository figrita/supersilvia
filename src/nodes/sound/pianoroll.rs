// SPDX-License-Identifier: AGPL-3.0-or-later

//! Piano Roll: a short piece of music that a hand draws on the node, played round and round or by a
//! trigger.
//!
//! **Its notes are in beats, and its cycle is a bar of four of them**, as a sequencer's is, so its
//! tempo is its Speed, 120 beats a minute at 1, or whatever clock is cabled into Time. It has no
//! tempo of its own beside that: a number of beats a minute would say one thing and the clock
//! another. It reads Time as the sequencers do ([`Clock`]), so rolls and sequencers on one clock stay
//! together.
//!
//! **Where it is in its notes is a function of Time**: the beat, less the one it began on, round
//! Length. A loop that nothing triggered began on beat 0. Play begins it at the event's own moment
//! inside the tick. [`MODE`] says what that does: a loop goes round from there, one that plays once
//! goes to its end, and one that is held goes round until what holds it is let go of.
//!
//! **A note never hangs.** What sounds is let go of where the notes end or begin again, where the
//! clock jumps, stands or turns to another mode, and where an edit takes a note away
//! ([`Notes::play`]).
//!
//! On a clock that runs backwards the notes do too, each held as long as forwards.

use crate::graph::PortType::{Action, UniformNumber};
use crate::graph::{Node, NodeId, Value};
use crate::nodes::action::Holds;
use crate::nodes::noterow::{self, By, Hand};
use crate::nodes::phasor::REACH;
use crate::nodes::sequencer::{Clock, STEPS_A_BAR, Went};
use crate::nodes::voices::Voices;
use crate::nodes::{
    Category, Choices, Control, CpuDef, CpuNode, Event, Gate, InputDef, NodeDef, OptionDef,
    OptionKind, Region, TickContext, Timing, ValueDef, ValueKind, timing,
};
use crate::timeline::grid::{BAR, Step};
use crate::timeline::hits::{NEAR, Span};
use crate::timeline::notes::{Note, NoteId, Notes, Said, Sounding, VOICES};

/// What its [`Notes`] are kept under, with their moments in beats. The port that is all it plays is
/// [`noterow::NOTES`].
pub const SNIPPET: &str = "snippet";
/// How many beats it is long.
pub const LENGTH: &str = "length";
pub const PLAY: &str = "play";
/// How many of its notes sound at once.
pub const MANY: &str = "voices";
/// What it does when it is played.
pub const MODE: &str = "mode";
pub const LOOP: &str = "loop";
pub const ONCE: &str = "once";
pub const HOLD: &str = "hold";
/// What a hand puts notes down on.
pub const GRID: &str = "grid";

/// The shortest it is and the longest, in beats.
pub const LENGTHS: (f32, f32) = (1.0, 64.0);

const BEATS: f64 = BAR as f64;

/// The steps of a sequencer in a beat.
const STEPS: f64 = STEPS_A_BAR as f64 / BEATS;

/// How near two places in the notes are one, in beats: less than anybody hears.
const SAME: f64 = 1e-4;

const MODES: Choices = &[(LOOP, "Loop"), (ONCE, "Once"), (HOLD, "Hold")];

/// The grids, as [`Step::ALL`] has them.
pub const GRIDS: Choices = &[
    ("off", "Off"),
    ("4", "1/4"),
    ("8", "1/8"),
    ("8t", "1/8T"),
    ("16", "1/16"),
    ("32", "1/32"),
];

pub static DEF: NodeDef = NodeDef {
    slug: "pianoroll",
    category: Category::Sound,
    icon: "📜",
    label: "Piano Roll",
    tooltip: "Plays a short piece of music that you draw on it. Cable Notes into a synth. Click to \
              put a note down, drag it to move it, and drag its end to make it longer. Loop plays \
              it round and round, Once plays it to its end at each press of Play, and Hold plays it \
              while Play is down. Speed 1 is 120 beats a minute, or cable a Master Gear a bar long \
              into Time.",
    inputs: timing::inputs![
        TIMING;
        InputDef {
            key: PLAY,
            label: "Play",
            ty: Action,
            control: Control::Press,
        },
        InputDef {
            key: LENGTH,
            label: "Length (beats)",
            ty: UniformNumber,
            control: Control::num(8.0, LENGTHS.0, LENGTHS.1, 1.0, ""),
        },
    ],
    hidden: &[InputDef {
        key: MANY,
        label: "Voices",
        ty: UniformNumber,
        control: Control::num(
            VOICES as f32,
            1.0,
            crate::timeline::notes::MOST_VOICES as f32,
            1.0,
            "",
        ),
    }],
    timing: Some(TIMING),
    options: timing::options![
        OptionDef {
            key: MODE,
            label: "Mode",
            default: LOOP,
            choices: MODES,
            kind: OptionKind::Runtime,
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: GRID,
            label: "Grid",
            default: "16",
            choices: GRIDS,
            kind: OptionKind::Presentation,
            in_region: true,
            ..OptionDef::EMPTY
        },
    ],
    row_headings: timing::ROW_HEADINGS,
    outputs: noterow::OUTPUTS,
    values: &[ValueDef {
        key: SNIPPET,
        label: "Notes",
        kind: ValueKind::Notes,
    }],
    regions: &[Region::Roll],
    cpu: Some(CpuDef {
        create: || Box::new(Roll::default()),
        integrates: true,
        live: false,
    }),
    ..NodeDef::EMPTY
};

const TIMING: Timing = Timing::repeating(0.5, bars).open(|node| bars(node).is_none());

/// How many bars it comes back in. None where that is a trigger's to say, or a cable's.
fn bars(node: &Node) -> Option<f64> {
    let length = timing::known(node, LENGTH)?;
    (node.option(MODE) == LOOP).then(|| beats(f64::from(length)) / BEATS)
}

/// A length there can be, of one that a cable says.
pub fn beats(length: f64) -> f64 {
    let (least, most) = LENGTHS;
    if length.is_finite() {
        length.clamp(f64::from(least), f64::from(most))
    } else {
        f64::from(least)
    }
}

/// The grid of a node's face.
pub fn grid(node: &Node) -> Step {
    let is = GRIDS.iter().position(|(key, _)| *key == node.option(GRID));
    is.map_or(Step::default(), |i| Step::ALL[i])
}

/// How many beats a minute it plays at by itself. None where a cable says how fast it goes.
pub fn tempo(node: &Node, is_cabled: impl Fn(&str) -> bool) -> Option<f32> {
    let still = 60.0 * (TIMING.pace * BEATS) as f32;
    if timing::runs_free(node) {
        (!is_cabled(timing::SPEED)).then(|| still * node.number(timing::SPEED))
    } else {
        (!is_cabled(timing::TIME)).then_some(still)
    }
}

/// What a new one plays: two bars of a chord each, broken over its lowest note.
pub fn first() -> Value {
    const BROKEN: [[u8; 8]; 2] = [
        [60, 64, 67, 71, 72, 71, 67, 64],
        [57, 60, 64, 69, 72, 69, 64, 60],
    ];
    let mut notes = Notes::new(String::new());
    let mut put = Vec::new();
    for (bar, (low, keys)) in [48, 53].into_iter().zip(BROKEN).enumerate() {
        let from = bar as f64 * BEATS;
        let note = |at: f64, long: f64, key: u8, velocity: f32| Note {
            id: NoteId::default(),
            at: from + at,
            long,
            key,
            velocity,
        };
        put.push(note(0.0, 3.75, low, 0.8));
        for (i, key) in keys.into_iter().enumerate() {
            let velocity = if i % 4 == 0 { 0.75 } else { 0.55 };
            put.push(note(i as f64 * 0.5, 0.5, key, velocity));
        }
    }
    notes.put(put);
    Value::Notes(notes)
}

// Each is a question of its own, and they go by any two together.
#[allow(clippy::struct_excessive_bools)]
struct Roll {
    clock: Clock,
    voices: Voices<By>,
    sounding: Vec<Sounding>,
    hand: Hand,
    /// The button on its Play.
    button: Gate,
    /// What is cabled into Play and is down.
    held: Holds,
    /// The mode it was in on the last tick.
    mode: &'static str,
    /// It plays, or would on a clock that moves.
    plays: bool,
    /// The beat of the clock its first one is on.
    from: f64,
    /// It is to begin where the clock is when it next moves.
    begins: bool,
    /// What it comes to next it is put into: a note that is held there begins.
    lands: bool,
    /// It was put here and plays, and the clock has not moved since.
    standing: bool,
    /// Where in its notes it is, in beats.
    place: Option<f64>,
}

impl Default for Roll {
    fn default() -> Self {
        Self {
            clock: Clock::default(),
            voices: Voices::new(usize::from(VOICES)),
            sounding: Vec::new(),
            hand: Hand::default(),
            button: Gate::default(),
            held: Holds::default(),
            mode: LOOP,
            plays: true,
            from: 0.0,
            begins: false,
            lands: true,
            standing: false,
            place: None,
        }
    }
}

/// What it says over a tick, and when in it, in seconds.
type Told = Vec<(Said, f64)>;

/// A part of a tick: the beats of the clock it goes over, and the seconds of the tick those are.
#[derive(Clone, Copy)]
struct Part {
    beats: (f64, f64),
    seconds: (f64, f64),
}

impl Roll {
    fn let_go(&mut self, at: f64, told: &mut Told) {
        told.extend(self.sounding.drain(..).map(|on| (Said::Off(on), at)));
    }

    /// It does not play any more.
    fn stop(&mut self, at: f64, told: &mut Told) {
        self.let_go(at, told);
        (self.plays, self.begins, self.place) = (false, false, None);
    }

    /// It goes by the clock's own count, as a loop does that nothing triggered.
    fn follow(&mut self) {
        (self.plays, self.begins, self.from) = (true, false, 0.0);
    }

    /// Play over a part of a tick.
    fn go(&mut self, notes: &Notes, long: f64, part: Part, told: &mut Told) {
        if !self.plays {
            return;
        }
        let (from, to) = part.beats;
        let is_back = to < from;
        if std::mem::take(&mut self.begins) {
            self.from = if is_back { from - long } else { from };
            self.lands = true;
        }
        let turned;
        let notes = if is_back {
            turned = backwards(notes, long);
            &turned
        } else {
            notes
        };
        // Where it is, by the way it goes: a clock that goes back is that far from the end.
        let turn = |place: f64| if is_back { long - place } else { place };
        let goes_round = self.mode != ONCE;
        let round = |at: f64| (at - ((at + NEAR) / long).floor() * long).max(0.0);
        let mut at = turn(from - self.from);
        if goes_round {
            at = round(at);
        }
        // Another length has it somewhere else.
        let was = self.place.map(turn);
        let off = was.map_or(0.0, |was| (was - at).abs());
        let off = if goes_round { off.min(long - off) } else { off };
        self.lands |= off > SAME;
        let mut left = (to - from).abs();
        let scale = if left > 0.0 {
            (part.seconds.1 - part.seconds.0) / left
        } else {
            0.0
        };
        let mut done = 0.0;
        loop {
            let room = (long - at).max(0.0);
            let ends = left >= room - NEAR;
            let over = if ends { room } else { left };
            done += over;
            let span = Span {
                from: at,
                to: at + over,
                at: done,
                lands: std::mem::take(&mut self.lands),
                leaves: ends,
            };
            let when = |into: f64| part.seconds.0 + into * scale;
            notes.play(&span, &mut self.sounding, |what, into| {
                told.push((what, when(into)));
            });
            if !ends {
                self.place = Some(turn(at + over));
                return;
            }
            if !goes_round {
                return self.stop(when(done), told);
            }
            (at, left, self.lands) = (0.0, (left - room).max(0.0), true);
        }
    }

    /// Whether a cable or a hand has Play down.
    fn is_held(&self) -> bool {
        self.held.is_held() || self.button.is_down()
    }

    /// Whether it has only just begun, so that a press as a loop comes round is not heard twice.
    fn has_begun(&self, long: f64) -> bool {
        let just = |at: f64| at.min(long - at) < SAME;
        self.plays && self.place.is_some_and(just)
    }
}

/// The notes as they come from the end.
fn backwards(notes: &Notes, long: f64) -> Notes {
    let mut turned = Notes::new(String::new());
    let within = notes.notes().iter().filter(|note| note.at < long - NEAR);
    let there = within.map(|note| {
        let end = note.end().min(long);
        Note {
            at: long - end,
            long: end - note.at,
            ..*note
        }
    });
    // Last first, which is in order the other way.
    turned.put(there.rev().collect());
    turned
}

impl CpuNode for Roll {
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// Where it is in its notes, in beats.
    fn playhead(&self) -> Option<f32> {
        self.place.map(|at| at as f32)
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let (mut told, mut out) = (Told::new(), Vec::new());
        let many = ctx.input(id, MANY).round();
        self.voices.resize(many as usize, 0.0, &mut out);
        self.hand.play(id, ctx, &mut self.voices, &mut out);
        let long = beats(ctx.input(id, LENGTH));
        let went = self.clock.read(id, ctx, BEATS);
        // What happens to Play, in order, and what did it: none is the hand.
        let presses = ctx.edges_from(id, PLAY).into_iter();
        let mut presses: Vec<_> = presses.map(|(from, e)| (e, Some(from))).collect();
        if let Some(edge) = self.button.set(ctx.pressed(id, PLAY)) {
            presses.insert(0, (Event::now(edge), None));
        }

        let is = ctx.option(id, MODE);
        let mode = MODES.iter().map(|(key, _)| *key).find(|key| *key == is);
        let mode = mode.unwrap_or(LOOP);
        if mode != self.mode {
            self.stop(0.0, &mut told);
            self.mode = mode;
            if mode == LOOP {
                self.follow();
                self.lands = true;
            }
        }
        let (from, to) = match went {
            Went::First(at) | Went::Jumped(at) => {
                self.stop(0.0, &mut told);
                if mode == LOOP {
                    self.follow();
                }
                (self.lands, self.standing) = (true, false);
                (at, at)
            }
            Went::Stood(at) => (at, at),
            Went::Moved(from, to) => {
                self.standing = false;
                (from, to)
            }
        };

        let nothing = Notes::new(String::new());
        let node = ctx.node(id);
        let notes = node.and_then(|n| n.values.get(SNIPPET)?.notes());
        let notes = notes.unwrap_or(&nothing);
        let dt = f64::from(ctx.dt);
        let moves = from != to;
        let part = |from_at: f64, to_at: f64| {
            let beat = |at: f64| {
                if dt > 0.0 {
                    from + (to - from) * at / dt
                } else {
                    to
                }
            };
            Part {
                beats: (beat(from_at), beat(to_at)),
                seconds: (from_at, to_at),
            }
        };
        // One whose cable was taken out while it was down does not let go of it.
        let has_lost = ctx.drop_gone(id, PLAY, &mut self.held);
        if has_lost && mode == HOLD && !self.is_held() {
            self.stop(0.0, &mut told);
        }
        let mut now = 0.0;
        for (event, from) in presses {
            let at = f64::from(event.at).clamp(now, dt);
            if moves && at > now {
                self.go(notes, long, part(now, at), &mut told);
                now = at;
            }
            if let Some(from) = from {
                self.held.hear(from, event);
            }
            if event.is_down() && !self.has_begun(long) {
                self.let_go(at, &mut told);
                (self.plays, self.begins, self.place) = (true, true, None);
            }
            if mode == HOLD && !self.is_held() {
                self.stop(at, &mut told);
            }
        }
        // Put on a step, it plays there at once, and anywhere else as the clock next moves, as a
        // sequencer does.
        let step = to * STEPS;
        let is_on = self.begins || (step - step.round()).abs() <= REACH;
        let was_put = is_on && matches!(went, Went::First(_) | Went::Jumped(_));
        if moves {
            self.go(notes, long, part(now, dt), &mut told);
        } else if was_put && Clock::is_driven(id, ctx) {
            self.go(notes, long, part(0.0, 0.0), &mut told);
            self.standing = true;
        } else if !self.standing || !ctx.time.playing {
            self.let_go(now, &mut told);
            self.lands = true;
        }
        noterow::publish(id, ctx, &mut self.voices, told, out);
    }
}
