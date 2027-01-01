// SPDX-License-Identifier: AGPL-3.0-or-later

//! Four-Track: four sounds recorded beside one another, each while the others are heard, and mixed to two
//! sides.
//!
//! It is four Tapes that keep time and a small mixer. What a track has is a mono file of the
//! project's, as a Tape's is, recorded to memory first ([`crate::audio::reel`]) and named by the node a
//! moment later, all the tracks of one take in one step of undo.
//!
//! **In a Loop the first recording says how long the tape is**, and it comes round on the sample that
//! ended at. Every one after it goes round in that length. Without Loop a recording makes the tape longer.
//!
//! **Left is made first and writes, and Right only reads** ([`super::super::NodeDef::speaks`]). Each output
//! is a unit of its own that follows the same buttons, so both are at the same place. Where what comes in
//! is laid at the place that plays, Right finds the new sound there already and takes what came in off it
//! again, so that the two sides hear one thing.
//!
//! **What is laid fades in and out over 20 ms** where it begins and ends in the middle of something, and
//! not at the ends of the recording that makes the loop, which meet.

use super::read::Fade;
use super::soundout::SPEAKERS;
use super::tape::{HEAR, Hears};
use super::{End, OUTPUT, Role, input, knob, moved};
use crate::audio::engine::{In, Io, SECOND, Setup, Told, Unit, unit, wave};
use crate::audio::loudness::Growing;
use crate::audio::reel::{self, LONGEST, May, Reeled, Side};
use crate::audio::reeling::{Keeper, LOST, Recorded, Track};
use crate::audio::samples::Samples;
use crate::graph::NodeId;
use crate::graph::PortType::{Action, UniformNumber};
use crate::nodes::action::Edge;
use crate::nodes::cpu::{TapeTrack, Tracks};
use crate::nodes::{
    Accepts, Category, Control, CpuDef, CpuNode, Family, Group, InputDef, NodeDef, OptionDef,
    OptionKind, OutputDef, OutputKind, Region, TickContext,
};
use std::array::from_fn;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

pub const TRACKS: usize = 4;

/// What one track's input, options and numbers are called.
pub struct Keys {
    pub input: &'static str,
    pub file: &'static str,
    pub arm: &'static str,
    pub mute: &'static str,
    pub solo: &'static str,
    pub level: &'static str,
    pub pan: &'static str,
    pub low: &'static str,
    pub high: &'static str,
}

const FOLDED: OptionDef =
    OptionDef::heading("mix", "Levels and Pans", false, OptionKind::Presentation);

const fn switch(key: &'static str, label: &'static str, on: bool) -> OptionDef {
    OptionDef {
        key,
        label,
        default: if on {
            crate::nodes::ON
        } else {
            crate::nodes::OFF
        },
        choices: crate::nodes::CHECK_CHOICES,
        kind: OptionKind::Runtime,
        in_region: true,
        ..OptionDef::EMPTY
    }
}

macro_rules! tracks {
    ($($n:literal $pan:literal $armed:literal)*) => {
        pub static KEYS: [Keys; TRACKS] = [$(Keys {
            input: concat!("track", $n),
            file: concat!("file", $n),
            arm: concat!("arm", $n),
            mute: concat!("mute", $n),
            solo: concat!("solo", $n),
            level: concat!("level", $n),
            pan: concat!("pan", $n),
            low: concat!("low", $n),
            high: concat!("high", $n),
        }),*];

        const INPUTS: &[InputDef] = &[
            $(input(concat!("track", $n), concat!("Track ", $n)),)*
            button("rec", "Rec"),
            button("play", "Play"),
            button("stop", "Stop"),
            $(
                moved(concat!("level", $n), concat!("Level ", $n), Control::num(0.8, 0.0, 1.5, 0.01, "")),
                knob(concat!("pan", $n), concat!("Pan ", $n), Control::num($pan, -1.0, 1.0, 0.01, "")),
            )*
            // Four tracks add up to more than one does.
            moved("level", "Level", Control::num(0.5, 0.0, 1.0, 0.01, "")),
        ];

        const ROWS: &[&str] = &[$(concat!("level", $n), concat!("pan", $n)),*];

        const HIDDEN: &[InputDef] = &[$(
            knob(concat!("low", $n), "Low", Control::num(0.0, -12.0, 12.0, 0.5, "dB")),
            knob(concat!("high", $n), "High", Control::num(0.0, -12.0, 12.0, 0.5, "dB")),
        )*];

        const OPTIONS: &[OptionDef] = &[
            OptionDef {
                key: "loop",
                label: "Loop",
                default: crate::nodes::ON,
                choices: crate::nodes::CHECK_CHOICES,
                kind: OptionKind::Runtime,
                checkbox: true,
                ..OptionDef::EMPTY
            },
            OptionDef {
                key: "lay",
                label: "Record",
                default: "over",
                choices: &[("over", "Replace"), (ON_TOP, "On Top")],
                kind: OptionKind::Runtime,
                ..OptionDef::EMPTY
            },
            HEAR,
            OptionDef {
                key: SPEAKERS,
                label: "Speakers",
                default: crate::nodes::ON,
                choices: crate::nodes::CHECK_CHOICES,
                kind: OptionKind::Runtime,
                checkbox: true,
                ..OptionDef::EMPTY
            },
            FOLDED,
            $(
                OptionDef {
                    key: concat!("file", $n),
                    label: concat!("Track ", $n),
                    kind: OptionKind::Asset,
                    accepts: Accepts::AUDIO,
                    in_region: true,
                    ..OptionDef::EMPTY
                },
                switch(concat!("arm", $n), concat!("Arm ", $n), $armed),
                switch(concat!("mute", $n), concat!("Mute ", $n), false),
                switch(concat!("solo", $n), concat!("Solo ", $n), false),
            )*
        ];
    };
}
tracks!(1 0.0 true  2 -0.4 false  3 0.4 false  4 0.0 false);

const ON_TOP: &str = "top";

const fn button(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: Action,
        control: Control::Press,
    }
}

const LEFT: &str = "left";
const RIGHT: &str = "right";

pub static DEF: NodeDef = NodeDef {
    slug: "fourtrack",
    category: Category::Sound,
    family: Some(Family::Tapes),
    icon: "🎙",
    label: "Four-Track",
    tooltip: "Records up to four sounds, one over another, and mixes them. Cable a sound into a track, \
              press its red button to arm it, and press Rec to begin and again to end. With Loop on, \
              the first recording sets how long the tape is, and it goes round from there. Play \
              starts from the beginning. Drag a track onto a timeline, or right-click it. It is \
              heard by itself: turn Speakers off where it goes on through a cable.",
    inputs: INPUTS,
    hidden: HIDDEN,
    row_headings: &[FOLDED.key],
    groups: &[Group {
        heading: FOLDED.key,
        rows: ROWS,
    }],
    options: OPTIONS,
    outputs: &[
        OutputDef {
            key: LEFT,
            label: "Left",
            ..OUTPUT
        },
        OutputDef {
            key: RIGHT,
            label: "Right",
            ..OUTPUT
        },
        OutputDef {
            key: "position",
            label: "Position",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
    ],
    regions: &[Region::FourTrack],
    cpu: Some(CpuDef {
        create: || Box::new(Desk::default()),
        // Where it is comes from what was played before.
        integrates: true,
        live: false,
    }),
    sound: Some(Role::Adds(|s| unit(FourTrack::new(s)))),
    speaks: Some(End {
        left: LEFT,
        right: Some(RIGHT),
        level: None,
        speaks: true,
    }),
    ..NodeDef::EMPTY
};

/// How long a recording takes to come in and go out in the middle of a track: 20 ms.
const PUNCH: i64 = SECOND as i64 / 50;

/// How long a step in what plays is let out over, where it jumps: 5 ms.
const STEP: usize = SECOND as usize / 200;

/// Where Low and High turn, in Hz.
const TURNS: [f64; 2] = [250.0, 3000.0];

/// What one track's unit knows of it.
struct Strip {
    input: In,
    level: In,
    pan: In,
    tone: [In; 2],
    is_armed: bool,
    /// Not muted, and soloed where any is.
    is_heard: bool,
    samples: Option<Samples>,
    reel: Reeled,
    file: u64,
}

struct FourTrack {
    /// This is the right side, which only reads.
    is_right: bool,
    play: In,
    stop: In,
    rec: In,
    level: In,
    loops: bool,
    on_top: bool,
    hears: Hears,
    strips: [Strip; TRACKS],
    by: u64,
    /// How much of its way a filter goes in a sample, for each of [`TURNS`].
    turns: [f64; 2],
}

impl FourTrack {
    fn new(s: &Setup<'_>) -> Self {
        let is_on = |key: &str| s.option(key) == crate::nodes::ON;
        let is_solo = KEYS.iter().any(|keys| is_on(keys.solo));
        Self {
            is_right: s.output() == RIGHT,
            play: s.input("play"),
            stop: s.input("stop"),
            rec: s.input("rec"),
            level: s.input("level"),
            loops: is_on("loop"),
            on_top: s.option("lay") == ON_TOP,
            hears: Hears::of(s.option(HEAR.key)),
            strips: from_fn(|i| {
                let keys = &KEYS[i];
                Strip {
                    input: s.input(keys.input),
                    level: s.input(keys.level),
                    pan: s.input(keys.pan),
                    tone: [s.hidden(i * 2), s.hidden(i * 2 + 1)],
                    is_armed: is_on(keys.arm),
                    is_heard: !is_on(keys.mute) && (!is_solo || is_on(keys.solo)),
                    samples: s.samples(keys.file),
                    reel: s.reel(i),
                    file: reel::name_of(s.option(keys.file)),
                }
            }),
            by: reel::writer(),
            turns: TURNS.map(|hertz| wave::toward(1.0 / (std::f64::consts::TAU * hertz))),
        }
    }
}

/// One track being recorded.
#[derive(Clone, Copy)]
struct Punch {
    /// How many samples ago what comes in was played, and how many ago it began.
    late: i64,
    gone: i64,
    /// Where it began, and where the next sample is laid.
    from: i64,
    at: i64,
    /// How many are still laid, once it was ended.
    left: Option<i64>,
    /// It makes the loop, whose ends meet.
    is_first: bool,
}

impl Punch {
    /// How much of what was played so many samples ago is laid, or heard.
    fn share(&self, late: i64) -> f64 {
        if self.is_first {
            return 1.0;
        }
        let over = PUNCH as f64;
        let come = (self.gone - late + 1) as f64 / over;
        let goes = self
            .left
            .map_or(1.0, |left| (left - (self.late - late)) as f64 / over);
        come.min(goes).clamp(0.0, 1.0)
    }
}

/// What one track remembers.
#[derive(Clone, Copy, Default)]
struct Lane {
    side: Side,
    punch: Option<Punch>,
    /// The last two samples it played, and a step in them on its way out.
    gave: [f64; 2],
    step: (f64, Fade),
    tone: [f64; 2],
}

/// Whether anything is recorded.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Records {
    #[default]
    No,
    /// What makes the loop, which is as long as it turns out to be.
    Loop,
    /// Something on a tape that has a length, or needs none.
    More,
}

#[derive(Clone, Default)]
struct State {
    /// It has played a sample.
    is_begun: bool,
    plays: bool,
    records: Records,
    at: i64,
    /// How long the tape is.
    len: i64,
    lanes: [Lane; TRACKS],
    told: Told,
}

impl State {
    /// Go somewhere else on the tape, or stop: what was heard goes on into what is heard next.
    fn jump(&mut self, to: i64) {
        self.at = to;
        for lane in &mut self.lanes {
            let [a, b] = lane.gave;
            // Where the last two samples were heading.
            lane.step = ((2.0 * a - b).clamp(-1.0, 1.0), Fade::over(STEP));
            lane.step.1.left = STEP + 1;
        }
    }
}

impl Unit for FourTrack {
    type State = State;

    fn start(&self) -> State {
        State::default()
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let is_coming = self.follow(s, io);
        let unders: [&[f32]; TRACKS] = from_fn(|i| self.strips[i].under());
        // Whether there was anything before this sample. The right side comes after the left, and would
        // find what that has laid since.
        let was_empty = if s.is_begun {
            s.len == 0
        } else {
            unders.iter().all(|under| under.is_empty())
        };
        s.is_begun = true;
        Self::measure(s, &unders);
        if io.may_be_pressed() {
            self.pressed(s, io, if self.is_right { was_empty } else { s.len == 0 });
        }
        self.punches(s, io, &unders);
        let plays = s.plays && !is_coming;
        let mut out = 0.0;
        for (i, strip) in self.strips.iter().enumerate() {
            let lane = &mut s.lanes[i];
            let comes = io.get(strip.input);
            let mut kept = if plays {
                f64::from(lane.side.at(&strip.reel.reel, unders[i], s.at))
            } else {
                0.0
            };
            if let Some(punch) = lane.punch {
                let lays_here = punch.late == 0 && punch.left != Some(0);
                if self.is_right && lays_here && plays {
                    kept -= comes * punch.share(0);
                } else if !self.on_top {
                    kept *= 1.0 - punch.share(0);
                }
                if !is_coming {
                    self.lay(lane, strip, comes, unders[i], s.len);
                }
            }
            if lane.step.1.left > STEP {
                // The first sample after a jump, which says how far it was.
                lane.step = (lane.step.0 - kept, Fade::over(STEP));
            }
            let sound = kept + lane.step.0 * lane.step.1.next();
            lane.gave = [kept, lane.gave[0]];
            let passes =
                strip.is_armed && strip.reel.may != May::Read && self.hears.lets(&strip.reel.reel);
            let sound = sound + if passes { comes } else { 0.0 };
            let sound = self.toned(lane, strip, sound, io);
            if strip.is_heard {
                let pan = io.get(strip.pan).clamp(-1.0, 1.0);
                let side = if self.is_right { 1.0 + pan } else { 1.0 - pan };
                out += sound * io.get(strip.level) * side.min(1.0);
            }
        }
        if plays {
            self.go_on(s, &unders);
        }
        let long = s.len.max(s.at);
        s.told.place = s.plays.then(|| (s.at as f32 / long.max(1) as f32).min(1.0));
        // The seconds it is at, and how many there are.
        s.told.part = [s.at, long].map(|at| (at as f64 / SECOND) as f32);
        out * io.get(self.level)
    }

    fn tells(&self, s: &State) -> Option<Told> {
        Some(s.told)
    }
}

impl Strip {
    fn under(&self) -> &[f32] {
        let landed = self.samples.as_ref().and_then(Samples::landed);
        landed.and_then(Result::ok).unwrap_or(&[])
    }
}

impl FourTrack {
    /// See what the reels have, as [`super::tape`] does. True while a file is still being read, which the
    /// others wait for.
    fn follow(&self, s: &mut State, io: &Io<'_>) -> bool {
        let mut is_coming = false;
        for (lane, strip) in s.lanes.iter_mut().zip(&self.strips) {
            let reel = &*strip.reel.reel;
            if strip.reel.may == May::Read {
                if io.may_be_pressed() {
                    lane.side = Side::look(reel, strip.file);
                }
            } else if self.is_right {
                if io.may_be_pressed() {
                    lane.side.follow(reel);
                }
            } else if lane.side.claim(reel, self.by, strip.file) && lane.punch.take().is_some() {
                lane.side.end(reel);
            }
            let samples = strip.samples.as_ref();
            is_coming |= !lane.side.is_bare() && samples.is_some_and(|s| s.landed().is_none());
        }
        is_coming
    }

    /// How long the tape is: as its longest track. While the loop is made it is not any length yet.
    fn measure(s: &mut State, unders: &[&[f32]; TRACKS]) {
        if s.records != Records::Loop {
            let lanes = s.lanes.iter().zip(unders);
            let long = lanes.map(|(lane, under)| lane.side.len(under.len()));
            s.len = long.max().unwrap_or(0) as i64;
        }
    }

    fn pressed(&self, s: &mut State, io: &Io<'_>, is_empty: bool) {
        let is_down = |on| io.edge(on) == Some(Edge::Down);
        if is_down(self.stop) {
            self.finish(s);
            if s.plays {
                s.plays = false;
                s.jump(0);
            }
        }
        if is_down(self.play) {
            self.finish(s);
            if s.len > 0 {
                s.plays = true;
                s.jump(0);
            }
        }
        if !is_down(self.rec) || self.strips[0].reel.may == May::Read {
            return;
        }
        if s.records != Records::No {
            self.finish(s);
            return;
        }
        let takes = |strip: &Strip| strip.is_armed && io.is_cabled(strip.input);
        if !self.strips.iter().any(takes) {
            return;
        }
        s.records = if self.loops && is_empty {
            Records::Loop
        } else {
            Records::More
        };
        if !s.plays {
            s.plays = true;
            s.jump(0);
        }
    }

    /// Nothing is recorded any more but what is still to come of it. Where that was the first of a loop,
    /// this is where it comes round.
    fn finish(&self, s: &mut State) {
        let is_first = match std::mem::take(&mut s.records) {
            Records::No => return,
            records => records == Records::Loop,
        };
        let long = s.at;
        for (lane, strip) in s.lanes.iter_mut().zip(&self.strips) {
            let Some(punch) = lane.punch.as_mut() else {
                continue;
            };
            end(punch);
            if is_first {
                lane.side.lengthen(&strip.reel.reel, long as usize);
            } else if !self.loops {
                let end = punch.from + punch.gone + PUNCH;
                lane.side.lengthen(&strip.reel.reel, end as usize);
            }
        }
        if is_first {
            s.len = long;
            s.jump(0);
        }
    }

    /// Begin each track that is to be recorded, and end each that is not any more.
    fn punches(&self, s: &mut State, io: &Io<'_>, unders: &[&[f32]; TRACKS]) {
        for (i, strip) in self.strips.iter().enumerate() {
            let lane = &mut s.lanes[i];
            let takes = s.records != Records::No && strip.is_armed && io.is_cabled(strip.input);
            match &mut lane.punch {
                Some(punch) if !takes => end(punch),
                None if takes => {
                    let reel = &*strip.reel.reel;
                    let is_bare = lane.side.len(unders[i].len()) == 0;
                    lane.side.begin(reel, is_bare);
                    lane.punch = Some(Punch {
                        late: reel.late.load(Relaxed).max(0),
                        gone: 0,
                        from: s.at,
                        at: s.at,
                        left: None,
                        is_first: s.records == Records::Loop,
                    });
                }
                _ => {}
            }
        }
    }

    /// Lay what `comes` in on a track that is recorded.
    fn lay(&self, lane: &mut Lane, strip: &Strip, comes: f64, under: &[f32], len: i64) {
        let Some(punch) = &mut lane.punch else {
            return;
        };
        let reel = &*strip.reel.reel;
        if punch.left != Some(0) && punch.gone >= punch.late {
            let share = punch.share(punch.late);
            let was = f64::from(lane.side.at(reel, under, punch.at));
            let was = if self.on_top {
                was
            } else {
                was * (1.0 - share)
            };
            let sound = (was + comes * share) as f32;
            lane.side.put(reel, punch.at, sound);
            punch.at += 1;
            if self.loops && !punch.is_first && len > 0 {
                punch.at %= len;
            }
        }
        punch.gone += 1;
        punch.left = punch.left.map(|left| left - 1);
        if punch.left.is_some_and(|left| left <= 0) {
            lane.side.end(reel);
            lane.punch = None;
        }
    }

    /// The next sample, or the first again.
    fn go_on(&self, s: &mut State, unders: &[&[f32]; TRACKS]) {
        s.at += 1;
        if s.at >= LONGEST as i64 {
            self.finish(s);
        }
        if s.records == Records::Loop || (s.records == Records::More && !self.loops) {
            return;
        }
        Self::measure(s, unders);
        if s.at >= s.len {
            s.plays = self.loops && s.len > 0;
            s.jump(0);
        }
    }

    fn toned(&self, lane: &mut Lane, strip: &Strip, sound: f64, io: &Io<'_>) -> f64 {
        let [low, high] = strip.tone.map(|db| io.get(db));
        let mut under = [0.0; 2];
        for ((z, go), under) in lane.tone.iter_mut().zip(self.turns).zip(&mut under) {
            *z += (sound - *z) * go;
            *under = *z;
        }
        let mut out = sound;
        if low != 0.0 {
            out += under[0] * (loud(low) - 1.0);
        }
        if high != 0.0 {
            out += (sound - under[1]) * (loud(high) - 1.0);
        }
        out
    }
}

/// What so many dB make of a loudness.
fn loud(db: f64) -> f64 {
    wave::exp2(db / 6.020_599_913_279_624)
}

/// Lay no more than what is still to come.
fn end(punch: &mut Punch) {
    if punch.left.is_none() {
        let over = if punch.is_first { 0 } else { PUNCH };
        punch.left = Some(punch.late + over);
    }
}

/// The half that has the files, and knows what is recorded.
#[derive(Default)]
struct Desk {
    tracks: [Kept; TRACKS],
    told: Option<Told>,
    position: f64,
    keeper: Keeper,
}

#[derive(Default)]
struct Kept {
    wanted: Option<PathBuf>,
    samples: Option<Samples>,
    reel: Reeled,
    drawn: Growing,
}

impl CpuNode for Desk {
    fn reset(&mut self) {
        (self.told, self.position) = (None, 0.0);
    }

    fn reset_in_place(&self) -> bool {
        true
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        self.told = ctx.told();
        let told = self.told.unwrap_or_default();
        self.position = told.place.map_or(self.position, f64::from);
        ctx.publish(id, "position", self.position);
        let late = ctx.ears(id);
        for (i, (kept, keys)) in self.tracks.iter_mut().zip(&KEYS).enumerate() {
            let file = ctx.path(id, keys.file);
            if kept.wanted != file {
                kept.samples = ctx.samples(id, keys.file);
                kept.wanted = file;
            }
            kept.reel = ctx.reel(id, i);
            if kept.reel.may != May::Read {
                if ctx.is_cabled(id, keys.input) {
                    let at = (f64::from(told.part[0]) * SECOND) as usize;
                    kept.track(keys.file).ready(at, late);
                }
                kept.drawn.follow(&kept.reel.reel);
            }
        }
        if self.tracks[0].reel.may == May::Keep {
            let tracks: [Track<'_>; TRACKS] = from_fn(|i| self.tracks[i].track(KEYS[i].file));
            self.keeper.look(&tracks);
        }
    }

    fn recorded(&mut self) -> Option<Recorded> {
        self.keeper.take()
    }

    fn error(&self) -> Option<String> {
        if self.tracks.iter().any(|t| t.reel.reel.has_lost()) {
            return Some(LOST.to_owned());
        }
        self.tracks.iter().zip(1..).find_map(|(track, nth)| {
            let landed = track.samples.as_ref()?.landed()?;
            Some(format!("track {nth}: {}", landed.err()?))
        })
    }

    fn waiting(&self) -> bool {
        let mut samples = self.tracks.iter().filter_map(|t| t.samples.as_ref());
        samples.any(|s| s.landed().is_none())
    }

    fn preparing(&self) -> bool {
        self.waiting()
    }

    fn playhead(&self) -> Option<f32> {
        self.told?.place
    }

    fn tracks(&self) -> Option<Tracks> {
        let each = self.tracks.iter().map(|track| {
            let landed = track.samples.as_ref().map(Samples::landed);
            let wave = track.drawn.wave().or_else(|| {
                let samples = track.samples.as_ref()?;
                samples.wave().map(Arc::clone)
            });
            TapeTrack {
                wave,
                is_coming: matches!(landed, Some(None)),
                is_broken: matches!(landed, Some(Some(Err(_)))),
                records: track.reel.reel.writing().is_some(),
            }
        });
        let [at, long] = self.told.unwrap_or_default().part;
        Some(Tracks {
            each: each.collect(),
            at: self.told.and_then(|told| told.place).map(|_| at),
            long,
        })
    }
}

impl Kept {
    fn track(&self, option: &'static str) -> Track<'_> {
        Track {
            reel: &self.reel.reel,
            under: self.samples.as_ref(),
            option,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PUNCH, SECOND};
    use crate::audio::samples::Samples;
    use crate::nodes::action::Edge;
    use crate::nodes::sound::bench::Bench;

    /// What no two samples of are the same.
    fn ramp(len: usize) -> Vec<f32> {
        (0..len).map(|i| i as f32 / len as f32 - 0.5).collect()
    }

    /// A Four-Track with every track as loud as it is, in the middle, and a Tape that plays `file` from the
    /// first sample into the first of them.
    fn desk(file: &[f32]) -> Bench {
        let mut b = Bench::new("fourtrack");
        b.set("level", 1.0);
        for n in 1..=4 {
            b.set(&format!("level{n}"), 1.0);
            b.set(&format!("pan{n}"), 0.0);
        }
        let source = b.add("tape");
        b.set_of(source, "level", 1.0);
        b.file_of(source, Samples::of(file.to_vec()));
        b.press_of(source, "play", 0, Edge::Down);
        b.cable(source, "sound", b.under, "track1");
        b.option("hear", "off");
        b
    }

    fn near(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    fn both(b: &Bench, seconds: f64) -> Vec<f32> {
        let (left, right) = (b.play_of("left", seconds), b.play_of("right", seconds));
        let apart = left
            .iter()
            .zip(&right)
            .position(|(l, r)| (l - r).abs() > 1e-5);
        assert_eq!(apart, None, "both sides hear one thing");
        left
    }

    /// The first recording makes the loop, which comes round on its sample, and is heard on both sides.
    #[test]
    fn the_first_take_is_the_loop() {
        let file = ramp(48_000);
        let mut b = desk(&file);
        b.press("rec", 1000, Edge::Down);
        b.press("rec", 9000, Edge::Down);
        let sound = both(&b, 0.8);
        assert!(sound[..9000].iter().all(|v| v.abs() < 1e-5));
        for at in [9000, 17_000, 25_000] {
            assert!(near(&sound[at + 240..at + 8000], &file[1240..9000]), "{at}");
        }
        b.option("hear", "on");
        let sound = both(&b, 0.18);
        assert!(near(&sound, &file[..sound.len()]), "it goes through");
    }

    /// A second track is as long as the first, whatever is recorded on it, and each keeps to its place.
    #[test]
    fn the_rest_go_round_in_its_length() {
        for late in [0, 700] {
            let file = ramp(48_000);
            let mut b = desk(&file);
            b.late = late;
            b.option("arm1", "off");
            b.option("arm2", "on");
            b.file_on("file1", Samples::of(vec![0.25; 10_000]));
            let source = b.source_of(b.under, "track1").0;
            b.cable(source, "sound", b.under, "track2");
            b.press("play", 0, Edge::Down);
            // Over the end of it.
            b.press("rec", 8000, Edge::Down);
            b.press("rec", 13_000, Edge::Down);
            let sound = both(&b, 0.6);
            let late = late as usize;
            // Until something is laid there, the first alone.
            assert!(near(&sound[300..8000], &vec![0.25; 7700]));
            let punch = PUNCH as usize;
            for i in 8000 + punch..13_000 {
                let (got, want) = (sound[10_000 + i], 0.25 + file[i + late]);
                // Where the tape comes round what steps is let out.
                if !(10_000..10_240).contains(&i) {
                    assert!((got - want).abs() < 1e-5, "{late}: {i}: {got} {want}");
                }
            }
            assert!(near(&sound[24_000..27_900], &vec![0.25; 3900]));
        }
    }

    /// Replace takes what was there off, On Top leaves it, and neither clicks.
    #[test]
    fn a_punch_replaces_or_is_laid_on_top() {
        for (lay, want) in [("over", 0.2), ("top", 0.5)] {
            let mut b = desk(&vec![0.2; 48_000]);
            b.option("lay", lay);
            b.file_on("file1", Samples::of(vec![0.3; 12_000]));
            b.press("play", 0, Edge::Down);
            b.press("rec", 3000, Edge::Down);
            b.press("rec", 8000, Edge::Down);
            let sound = both(&b, 0.5);
            let at = |i: usize| (sound[12_000 + i] - want).abs() < 1e-5;
            assert!((4000..8000).all(at), "{lay}: {}", sound[17_000]);
            assert!((sound[14_000] - 0.3).abs() < 1e-5 && (sound[21_500] - 0.3).abs() < 1e-5);
            let leaps = sound[300..].windows(2).map(|w| (w[1] - w[0]).abs());
            assert!(leaps.fold(0.0, f32::max) < 2e-3, "{lay}");
        }
    }

    /// Without Loop a recording makes the tape longer and it stops at the end.
    #[test]
    fn without_loop_the_tape_gets_longer() {
        let mut b = desk(&vec![0.2; 48_000]);
        b.option("loop", "off");
        b.press("rec", 0, Edge::Down);
        b.press("rec", 9000, Edge::Down);
        b.press("play", 20_000, Edge::Down);
        let sound = both(&b, 0.8);
        assert!(sound[10_200..20_000].iter().all(|v| v.abs() < 1e-5));
        assert!(sound[21_000..28_900].iter().all(|v| (v - 0.2).abs() < 1e-5));
        assert!(sound[30_500..].iter().all(|v| v.abs() < 1e-5));
    }

    /// Mute, Solo, Pan and the two tone knobs do what they say.
    #[test]
    fn the_strips_mix() {
        let mut b = Bench::new("fourtrack");
        b.set("level", 1.0);
        for (n, value) in [(1, 0.1), (2, 0.2), (3, 0.4)] {
            b.set(&format!("level{n}"), 1.0);
            b.set(&format!("pan{n}"), 0.0);
            b.file_on(&format!("file{n}"), Samples::of(vec![value; 24_000]));
        }
        b.press("play", 0, Edge::Down);
        let at = |b: &Bench, out| b.play_of(out, 0.2)[9000];
        assert!((at(&b, "left") - 0.7).abs() < 1e-5);
        b.option("mute1", "on");
        b.set("pan2", 1.0);
        assert!((at(&b, "left") - 0.4).abs() < 1e-5 && (at(&b, "right") - 0.6).abs() < 1e-5);
        b.option("solo2", "on");
        assert!(at(&b, "left").abs() < 1e-5 && (at(&b, "right") - 0.2).abs() < 1e-5);
        // What stands still is all low.
        b.keep("low2", 6.0206);
        b.keep("high2", -12.0);
        assert!((at(&b, "right") - 0.4).abs() < 1e-3, "{}", at(&b, "right"));
        assert!(b.play((240.0 / SECOND).max(0.01)).len() > 200);
    }
}
