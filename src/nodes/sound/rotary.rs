// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rotary: a cabinet with a horn that turns over a drum that turns, and a microphone on either side of it.
//!
//! What is over 800 Hz comes out of the horn and the rest out of the drum. **The horn is a place that moves**: its mouth
//! goes round in a circle and the sound takes as long as it is far, which is the pitch going up and down, and it is
//! loud and bright where it faces the microphone. The drum is a scoop over a speaker that stands still, so it is
//! louder and quieter and its pitch hardly moves. Two walls give back what goes the other way.
//!
//! **Each output is a whole cabinet of its own** and both have to turn together, also where one was cabled later. So
//! a rotor that has got to its speed slides to where the show's clock has it, and one that stops goes on to the front.
//!
//! # Where the numbers come from
//!
//! - **Measured by others**: the horn's radius and the speeds and times of the two rotors, which are near what the owner of one
//!   cabinet timed (horn 46 and 405 turns a minute in 0.9 s, drum 38 and 395 in 5.5 s and 4.8 s back) and what the open
//!   organ setBfree has.
//! - **By ear**: how much duller and quieter each is from behind, how far the drum seems to move, and the walls.

use super::filter::Tuned;
use super::line::Line;
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::graph::NodeId;
use crate::graph::PortType::Action;
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Family, Gate, InputDef, NodeDef, OptionDef, OptionKind,
    OutputDef, TickContext,
};

const SPEEDS: crate::nodes::Choices = &[("stop", "Stop"), ("slow", "Slow"), ("fast", "Fast")];

const fn action(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: Action,
        control: Control::Press,
    }
}

const RIGHT: &str = "right";

pub static DEF: NodeDef = NodeDef {
    slug: "rotary",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "🌪",
    label: "Rotary",
    tooltip: "A speaker that spins: a horn for the high part, and a drum under it for the low. Switch \
              goes to Fast, and from Fast to Slow, and a pedal or a cable may press it. The horn takes \
              about a second to get there and the drum several. Left and Right are two microphones, \
              and a small Distance has them close, where it turns the most. \
              Several notes come out as one sound.",
    inputs: &[
        input("input", "Sound In"),
        action("switch", "Switch"),
        action("halt", "Stop"),
        knob(
            "distance",
            "Distance",
            Control::num_log(0.5, 0.3, 3.0, 0.01, "m"),
        ),
        knob("mix", "Mix", Control::num(1.0, 0.0, 1.0, 0.01, "")),
    ],
    options: &[OptionDef {
        key: "speed",
        label: "Speed",
        default: "slow",
        choices: SPEEDS,
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    outputs: &[
        OutputDef {
            key: "left",
            label: "Left",
            ..OUTPUT
        },
        OutputDef {
            key: RIGHT,
            label: "Right",
            ..OUTPUT
        },
    ],
    cpu: Some(CpuDef {
        create: || Box::new(Pedals::default()),
        integrates: false,
        live: false,
    }),
    sound: Some(Role::Adds(|s| {
        let speed = s.option("speed");
        unit(Rotary {
            input: s.input("input"),
            distance: s.input("distance"),
            mix: s.input("mix"),
            speed: SPEEDS.iter().position(|(k, _)| *k == speed).unwrap_or(0),
            side: if s.output() == RIGHT { SIDE } else { -SIDE },
            split: Tuned::new(SPLIT, 0.5),
            dulls: wave::toward(1.0 / (std::f64::consts::TAU * DULL)),
        })
    })),
    ..NodeDef::EMPTY
};

/// The half that is pressed. What it does is a pick of Speed, so the row says what is so.
#[derive(Default)]
struct Pedals {
    switch: Gate,
    halt: Gate,
}

impl CpuNode for Pedals {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn reset_in_place(&self) -> bool {
        true
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let is_fast = ctx.option(id, "speed") == "fast";
        let is_odd = ctx.downs(id, "switch", &mut self.switch) % 2 == 1;
        if ctx.downs(id, "halt", &mut self.halt) > 0 {
            ctx.write_option(id, "speed", "stop");
        } else if is_odd {
            ctx.write_option(id, "speed", if is_fast { "slow" } else { "fast" });
        }
    }
}

/// Where the sound is parted, in Hz.
const SPLIT: f64 = 800.0;

/// How far round each microphone is from the front, in turns.
const SIDE: f64 = 0.19;

/// The speed of sound, as how many samples it takes for a meter.
const METER: f64 = SECOND / 343.0;

/// One rotor: how often a second it turns at Stop, Slow and Fast, how soon it is most of the way up to a speed and down to
/// one, in seconds, and the way it goes round.
struct Rotor {
    speeds: [f64; 3],
    up: f64,
    down: f64,
    way: f64,
}

const HORN: Rotor = Rotor {
    speeds: [0.0, 0.8, 6.7],
    up: 0.33,
    down: 0.35,
    way: 1.0,
};
const DRUM: Rotor = Rotor {
    speeds: [0.0, 0.66, 6.0],
    up: 1.8,
    down: 1.6,
    way: -1.0,
};

/// How slowly one that stops goes on to the front, in turns a second.
const CREEPS: f64 = 0.12;
/// And how far off its speed one may be to slide to where the clock has it, as a part of that speed.
const SLIDES: f64 = 0.03;

/// How far the mouth of the horn is from the middle, and how far the drum's seems to be, in meters.
const ROUND: [f64; 2] = [0.19, 0.04];
/// What is over this, in Hz, is less behind the horn.
const DULL: f64 = 1800.0;

/// The walls: how far round each is, how much longer the way is by it, in samples, and how much comes back.
const WALLS: [(f64, f64, f64); 2] = [(0.42, 150.0, 0.22), (-0.3, 263.0, 0.16)];

struct Rotary {
    input: In,
    distance: In,
    mix: In,
    speed: usize,
    side: f64,
    split: Tuned,
    dulls: f64,
}

/// Where a rotor is, in turns from the front, and how fast, in turns a second.
#[derive(Clone, Copy, Default)]
struct Turning {
    at: f64,
    speed: f64,
}

impl Turning {
    fn step(&mut self, rotor: &Rotor, to: usize, now: i64) {
        let to = rotor.speeds[to];
        let long = if to > self.speed {
            rotor.up
        } else {
            rotor.down
        };
        self.speed += (to - self.speed) / (long * SECOND);
        if to == 0.0 {
            if self.at == 0.0 && self.speed <= CREEPS {
                self.speed = 0.0;
                return;
            }
            self.speed = self.speed.max(CREEPS);
            self.at += self.speed / SECOND;
            if self.at >= 1.0 {
                self.at = if self.speed <= CREEPS {
                    0.0
                } else {
                    self.at - 1.0
                };
            }
            return;
        }
        let mut goes = self.speed;
        if (to - self.speed).abs() < SLIDES * to {
            let off = clocked(to, now) - self.at;
            let off = off - off.round();
            goes += (off * 2.0).clamp(-SLIDES * to, SLIDES * to);
        }
        self.at += goes / SECOND;
        self.at -= self.at.floor();
    }
}

/// Where a rotor of this speed is at a sample of the show.
fn clocked(speed: f64, now: i64) -> f64 {
    let at = now as f64 * (speed / SECOND);
    at - at.floor()
}

#[derive(Clone)]
struct State {
    is_new: bool,
    horn: Turning,
    drum: Turning,
    low: [f64; 2],
    lines: [Line; 2],
    /// What is left of each way from the horn with its high part gone.
    dull: [f64; 1 + WALLS.len()],
}

/// How far something on a circle round the middle is from a microphone, in meters.
fn way(round: f64, distance: f64, facing: f64) -> f64 {
    (round * round + distance * distance - 2.0 * round * distance * facing).sqrt()
}

impl Unit for Rotary {
    type State = State;

    fn start(&self) -> State {
        State {
            is_new: true,
            horn: Turning::default(),
            drum: Turning::default(),
            low: [0.0; 2],
            lines: [Line::new(512), Line::new(64)],
            dull: [0.0; 1 + WALLS.len()],
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        let now = io.now();
        for (turning, rotor) in [(&mut s.horn, &HORN), (&mut s.drum, &DRUM)] {
            if s.is_new {
                // A cabinet that is there has been turning.
                turning.speed = rotor.speeds[self.speed];
                turning.at = clocked(turning.speed, now);
            }
            turning.step(rotor, self.speed, now);
        }
        s.is_new = false;

        let dry = io.get(self.input);
        // The two parts, as far round as each other everywhere, so that they add up to all of it.
        let (low, band) = self.split.step(&mut s.low, dry);
        let high = low + band - dry;
        s.lines[0].write(high);
        s.lines[1].write(low);

        let distance = io.get(self.distance).clamp(0.25, 5.0);
        let near = distance - ROUND[0];
        // As loud on the whole from anywhere, and the nearer the more it changes.
        let even = 2.0 * near / (1.0 + near / (distance + ROUND[0]));
        let mut horn = 0.0;
        let heard = [(0.0, 0.0, 1.0)].into_iter().chain(WALLS);
        for ((round, later, much), dull) in heard.zip(&mut s.dull) {
            let facing = wave::cos(s.horn.at * HORN.way - self.side - round);
            let far = way(ROUND[0], distance, facing);
            let x = s.lines[0].read_smooth(2.0 + later + (far - near) * METER);
            *dull += (x - *dull) * self.dulls;
            if dull.abs() < 1e-18 {
                *dull = 0.0;
            }
            // Half the way round it has lost the most of its high part, and some of all of it.
            let behind = 0.5 - 0.5 * facing;
            let x = *dull + (x - *dull) * (1.0 - 0.85 * behind);
            horn += x * much * (1.0 - 0.35 * behind) * even / far;
        }
        let facing = wave::cos(s.drum.at * DRUM.way - self.side);
        let far = way(ROUND[1], distance, facing);
        let behind = 0.5 - 0.5 * facing;
        // From close by more of it is heard, as it is of the horn.
        let deep = 0.62 / (0.8 + 0.4 * distance);
        let drum = s.lines[1].read_smooth(2.0 + (far - near) * METER) * (1.15 - deep * behind);

        let mix = io.get(self.mix).clamp(0.0, 1.0);
        dry * (1.0 - mix) + (drum + horn) * mix
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::sound::bench::{Bench, level, peak, power_at};

    /// How long a rotor takes from one speed to 95% of the way to another.
    fn takes(rotor: &Rotor, from: usize, to: usize) -> f64 {
        let (was, will) = (rotor.speeds[from], rotor.speeds[to]);
        let mut turning = Turning {
            at: 0.0,
            speed: was,
        };
        let mut now = 0;
        while (turning.speed - will).abs() > 0.05 * (was - will).abs() {
            turning.step(rotor, to, now);
            now += 1;
        }
        now as f64 / SECOND
    }

    /// The horn is there in a second and the drum in five or so.
    #[test]
    fn the_drum_is_the_heavy_one() {
        for (rotor, least, most) in [(&HORN, 0.8, 1.2), (&DRUM, 4.5, 6.0)] {
            for (from, to) in [(1, 2), (2, 1), (0, 2)] {
                let long = takes(rotor, from, to);
                assert!((least..most).contains(&long), "{from} {to}: {long}");
            }
        }
    }

    /// It turns as often as it says, and two that were begun at different times turn together.
    #[test]
    fn two_sides_find_each_other() {
        for (speed, hertz) in [(1, 0.8), (2, 6.7)] {
            let mut one = Turning::default();
            let mut other = Turning {
                at: 0.5,
                speed: 3.0,
            };
            let mut turns = 0;
            for now in 0..40 * 48_000 {
                let was = one.at;
                one.step(&HORN, speed, now);
                turns += u32::from(now >= 20 * 48_000 && one.at < was);
                if now > 7_000 {
                    other.step(&HORN, speed, now);
                }
            }
            let off = one.at - other.at;
            assert!((off - off.round()).abs() < 1e-3, "{speed}: {off}");
            assert!((f64::from(turns) / 20.0 - hertz).abs() < 0.06, "{turns}");
        }
    }

    /// Stop ends at the front and stays there, from wherever it was.
    #[test]
    fn it_stops_at_the_front() {
        for at in [0.1, 0.73] {
            for rotor in [&HORN, &DRUM] {
                let mut turning = Turning { at, speed: 6.0 };
                for now in 0..25 * 48_000 {
                    turning.step(rotor, 0, now);
                }
                assert_eq!((turning.at, turning.speed), (0.0, 0.0));
            }
        }
    }

    /// A tone through it, all Mix, from a second in.
    fn through(speed: &str, pitch: f64, side: &'static str) -> Vec<f32> {
        let mut bench = Bench::new("rotary");
        bench.option("speed", speed);
        let tone = bench.add("tone");
        bench.set_of(tone, "pitch", pitch);
        bench.set_of(tone, "level", 0.2);
        bench.cable(tone, "sound", bench.under, "input");
        bench.play_of(side, 4.0)[48_000..].to_vec()
    }

    /// How loud it is by pieces of 10 ms.
    fn loud(sound: &[f32]) -> Vec<f64> {
        sound.chunks(480).map(level).collect()
    }

    fn spread(all: &[f64]) -> f64 {
        let most = all.iter().copied().fold(0.0, f64::max);
        let least = all.iter().copied().fold(f64::MAX, f64::min);
        20.0 * (most / least).log10()
    }

    /// The horn is louder and quieter 6.7 times a second, bends the pitch, and the two sides are not the same.
    /// The drum hardly bends it.
    #[test]
    fn it_goes_round() {
        let (left, right) = (
            through("fast", 2400.0, "left"),
            through("fast", 2400.0, "right"),
        );
        for side in [&left, &right] {
            let all = loud(side);
            let middle = all.iter().sum::<f64>() / all.len() as f64;
            let turn = |hertz: f64| {
                let parts = all.iter().enumerate().map(|(i, v)| {
                    let at = std::f64::consts::TAU * hertz * i as f64 / 100.0;
                    ((v - middle) * at.cos(), (v - middle) * at.sin())
                });
                let (a, b) = parts.fold((0.0, 0.0), |(a, b), (x, y)| (a + x, b + y));
                a.hypot(b)
            };
            let best = (10..200).map(|i| f64::from(i) * 0.1);
            let best = best.max_by(|a, b| turn(*a).total_cmp(&turn(*b))).unwrap();
            assert!((best - 6.7).abs() < 0.15, "{best}");
            let deep = spread(&all);
            assert!((6.0..24.0).contains(&deep), "{deep}");
        }
        let off = left.iter().zip(&right).map(|(a, b)| (a - b).abs());
        assert!(off.fold(0.0, f32::max) > 0.05);

        // How far the pitch goes, where it is loud enough to be known.
        let cents = |sound: &[f32], hz: f64| {
            let ups: Vec<f64> = sound
                .windows(2)
                .enumerate()
                .filter(|(_, w)| w[0] <= 0.0 && w[1] > 0.0)
                .map(|(i, w)| i as f64 + f64::from(w[0] / (w[0] - w[1])))
                .collect();
            let many = (hz / 150.0) as usize + 2;
            let all = ups.windows(many);
            let all = all.map(|w| (many - 1) as f64 * SECOND / (w[many - 1] - w[0]) / hz);
            let mut all: Vec<f64> = all.map(|by| 1200.0 * by.log2().abs()).collect();
            all.sort_by(f64::total_cmp);
            all[all.len() * 95 / 100]
        };
        let (horn, drum) = (
            cents(&left, 2400.0),
            cents(&through("fast", 110.0, "left"), 110.0),
        );
        eprintln!("horn {horn:.1} cents, drum {drum:.1}");
        assert!((20.0..70.0).contains(&horn), "{horn}");
        assert!(drum < 12.0, "{drum}");
        let deep = spread(&loud(&through("fast", 110.0, "left"))[..]);
        assert!(deep > 2.0, "{deep}");
    }

    /// Standing still it lets every pitch through about as loud as it came, 800 Hz as well, and Mix at 0 is
    /// the sound itself.
    #[test]
    fn nothing_is_lost_where_it_parts() {
        for pitch in [80.0, 300.0, 800.0, 1100.0, 3000.0] {
            let sound = through("stop", pitch, "left");
            let db = 20.0 * (level(&sound) / (0.2 / 2f64.sqrt())).log10();
            assert!((-6.0..3.0).contains(&db), "{pitch}: {db}");
            assert!(power_at(&sound, pitch) > 0.0);
        }
        let mut bench = Bench::new("rotary");
        bench.set("mix", 0.0);
        bench.input_number("input", 0.25);
        assert!(bench.play(0.1).iter().all(|v| *v == 0.25));
    }

    /// Nothing in, nothing out. And the loudest that goes in, from as near as it may be, comes back out
    /// no more than twice as loud, whatever is turned.
    #[test]
    fn it_is_quiet_and_stays_whole() {
        let mut bench = Bench::new("rotary");
        bench.option("speed", "fast");
        bench.input_number("input", 0.0);
        assert_eq!(peak(&bench.play(0.5)), 0.0);

        let mut bench = Bench::new("rotary");
        bench.option("speed", "fast");
        let hiss = bench.add("hiss");
        bench.set_of(hiss, "level", 1.0);
        bench.cable(hiss, "sound", bench.under, "input");
        for t in 0..20 {
            bench.turn("distance", t * 4800, if t % 2 == 0 { 0.3 } else { 3.0 });
        }
        let sound = bench.play(3.0);
        assert!(peak(&sound) < 2.5, "{}", peak(&sound));
    }
}
