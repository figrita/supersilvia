// SPDX-License-Identifier: AGPL-3.0-or-later

//! Limiter: nothing louder than Ceiling comes out.
//!
//! It hears a sound 2 ms before it gives it, so it is down by the time that something loud is there. What each
//! sample would have to be turned down to is held for as long as any sample in those 2 ms wants it, let go of over
//! Release, and the mean of the last 2 ms of that is what the sound is turned down to. Every part of that mean is
//! as low as the sample that comes out needs, so the mean is too, and nothing has to be cut off.

use super::line::Line;
use super::{OUTPUT, Role, input, knob};
use crate::audio::engine::{In, Io, Unit, unit, wave};
use crate::nodes::{Category, Control, Family, NodeDef};

pub static DEF: NodeDef = NodeDef {
    slug: "limiter",
    category: Category::Sound,
    family: Some(Family::Mixing),
    icon: "🛑",
    label: "Limiter",
    tooltip: "Nothing louder than Ceiling comes out, whatever goes in. Put one last, before Sound \
              Out, so that a surprise does not hurt. Gain pushes a sound into it, which makes \
              all of it louder. It is 2 ms late. Several notes come out as one sound.",
    inputs: &[
        input("input", "Sound In"),
        knob("gain", "Gain", Control::num(0.0, 0.0, 36.0, 0.1, "dB")),
        knob(
            "ceiling",
            "Ceiling",
            Control::num(-1.0, -36.0, 0.0, 0.1, "dB"),
        ),
        knob(
            "release",
            "Release",
            Control::num_log(0.15, 0.01, 2.0, 0.001, "s"),
        ),
    ],
    outputs: &[OUTPUT],
    sound: Some(Role::Adds(|s| {
        unit(Limiter {
            input: s.input("input"),
            gain: s.input("gain"),
            ceiling: s.input("ceiling"),
            release: s.input("release"),
        })
    })),
    ..NodeDef::EMPTY
};

/// What twice as loud is, in dB.
const TWICE: f64 = 6.020_599_913_279_624;

/// How many samples it hears ahead, the one that comes out among them: 2 ms.
const AHEAD: usize = 96;

/// The whole of a sound, as the mean counts it: in whole numbers, so that what is added to it is taken away again to
/// the last bit, however long it runs.
const WHOLE: f64 = (1u64 << 40) as f64;

struct Limiter {
    input: In,
    gain: In,
    ceiling: In,
    release: In,
}

/// The least of the last [`AHEAD`] numbers: those that are less than all that came after them, in order.
#[derive(Clone)]
struct Least {
    kept: [(f64, u64); AHEAD],
    first: usize,
    many: usize,
    now: u64,
}

impl Least {
    fn of(&mut self, v: f64) -> f64 {
        while self.many > 0 && self.kept[(self.first + self.many - 1) % AHEAD].0 >= v {
            self.many -= 1;
        }
        if self.many > 0 && self.kept[self.first].1 + AHEAD as u64 <= self.now {
            self.first = (self.first + 1) % AHEAD;
            self.many -= 1;
        }
        self.kept[(self.first + self.many) % AHEAD] = (v, self.now);
        self.many += 1;
        self.now += 1;
        self.kept[self.first].0
    }
}

#[derive(Clone)]
struct State {
    late: Line,
    least: Least,
    /// How much of the sound is let through, before the mean, and the last of those and their sum.
    open: f64,
    opens: [i64; AHEAD],
    at: usize,
    sum: i64,
    release: (f64, f64),
}

impl Unit for Limiter {
    type State = State;

    fn start(&self) -> State {
        State {
            late: Line::new(AHEAD),
            least: Least {
                kept: [(1.0, 0); AHEAD],
                first: 0,
                many: 0,
                now: 0,
            },
            open: 1.0,
            opens: [WHOLE as i64; AHEAD],
            at: 0,
            sum: WHOLE as i64 * AHEAD as i64,
            release: (f64::NAN, 0.0),
        }
    }

    fn step(&self, s: &mut State, io: &Io<'_>) -> f64 {
        // As a line has it, so that what is measured is what comes out.
        let x = f64::from((io.get(self.input) * wave::exp2(io.get(self.gain) / TWICE)) as f32);
        // Ceiling goes into what each sample wants as it comes in, and comes out with it.
        let ceiling = wave::exp2(io.get(self.ceiling).min(0.0) / TWICE);
        let want = s.least.of((ceiling / x.abs().max(ceiling)).min(1.0));
        let time = io.get(self.release).max(0.001);
        if time.to_bits() != s.release.0.to_bits() {
            s.release = (time, wave::toward(time));
        }
        s.open = want.min(s.open + (1.0 - s.open) * s.release.1);
        if s.open > 1.0 - 1e-7 {
            s.open = want;
        }
        let open = (s.open * WHOLE) as i64;
        s.sum += open - s.opens[s.at];
        s.opens[s.at] = open;
        s.at = (s.at + 1) % AHEAD;
        s.late.write(x);
        s.late.read(AHEAD) * (s.sum as f64 / (WHOLE * AHEAD as f64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::sound::bench::{Bench, level, peak};

    const CEILING: f64 = 0.891_250_938;

    /// A hiss 36 dB too loud, and a tone whose loudness jumps: never over Ceiling, and close under it.
    #[test]
    fn nothing_is_over_the_ceiling() {
        for (ceiling, most) in [(-1.0, CEILING), (-20.0, 0.1)] {
            for source in ["hiss", "tone"] {
                let mut bench = Bench::new("limiter");
                bench.set("gain", 36.0);
                bench.set("ceiling", ceiling);
                bench.set("release", 0.01);
                let from = bench.add(source);
                bench.set_of(from, "level", 1.0);
                bench.cable(from, "sound", bench.under, "input");
                let most_heard = f64::from(peak(&bench.play(2.0)));
                assert!(most_heard <= most * 1.000_001, "{source}: {most_heard}");
                assert!(most_heard > most * 0.9, "{source}: {most_heard}");
            }
        }
    }

    /// One loud sample after silence is turned down before it is there, and let go of after.
    #[test]
    fn a_click_is_met() {
        let mut bench = Bench::new("limiter");
        bench.input_number("input", 0.5);
        for t in 0..30 {
            bench.turn(
                "gain",
                24_000 + t * 1600,
                if t % 2 == 0 { 36.0 } else { 0.0 },
            );
        }
        let sound = bench.play(3.0);
        assert!(f64::from(peak(&sound)) <= CEILING * 1.000_001);
        assert!((sound[140_000] - 0.5).abs() < 1e-3, "{}", sound[140_000]);
    }

    /// What is under Ceiling is the sound itself, 95 samples late, to the bit.
    #[test]
    fn a_quiet_sound_is_left_alone() {
        let set = |bench: &mut Bench, node| bench.set_of(node, "level", 0.8);
        let mut plain = Bench::new("tone");
        let under = plain.under;
        set(&mut plain, under);
        let mut bench = Bench::new("limiter");
        let tone = bench.add("tone");
        set(&mut bench, tone);
        bench.cable(tone, "sound", bench.under, "input");
        let (plain, sound) = (plain.play(0.5), bench.play(0.5));
        assert_eq!(sound[AHEAD - 1..], plain[..plain.len() + 1 - AHEAD]);
    }

    /// A sine that is pushed 12 dB over is a sine still: it is turned down and not cut off.
    #[test]
    fn it_turns_down_and_does_not_cut() {
        let mut bench = Bench::new("limiter");
        bench.set("gain", 12.0);
        let tone = bench.add("tone");
        bench.set_of(tone, "pitch", 1000.0);
        bench.set_of(tone, "level", 1.0);
        bench.cable(tone, "sound", bench.under, "input");
        let sound = bench.play(1.5);
        let got = level(&sound[48_000..]) * 2f64.sqrt() / CEILING;
        assert!((0.97..1.001).contains(&got), "{got}");
    }

    #[test]
    fn the_least_is_the_least_of_the_last() {
        let all: Vec<f64> = (0..1000u64).map(|i| (i * i * 7919 % 1009) as f64).collect();
        let mut least = Least {
            kept: [(0.0, 0); AHEAD],
            first: 0,
            many: 0,
            now: 0,
        };
        for i in 0..all.len() {
            let want = all[i.saturating_sub(AHEAD - 1)..=i]
                .iter()
                .fold(f64::MAX, |a, b| a.min(*b));
            assert_eq!(least.of(all[i]), want, "{i}");
        }
    }
}
