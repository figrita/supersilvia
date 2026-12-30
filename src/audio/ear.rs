// SPDX-License-Identifier: AGPL-3.0-or-later

//! What comes in from outside, as a sound in a patch: the sound an Audio In and the Main Input
//! give ([`Hearing`]).
//!
//! **The engine takes it from here itself**, not a tick for it: a device's thread puts its blocks
//! down ([`Ear::push`]) and the thread that makes the sound picks them up, so a frame that is late
//! leaves no hole in what is sung.
//!
//! Two clocks meet here. The device counts by its own, and nothing says that its second is as long
//! as the speakers'. So what is read stays a little behind what came: far enough that the next
//! block is there before it is due, which is found out by listening, and no further. Where the two
//! drift it is read a hair faster or slower for a second, by no more than [`BEND`]. The rest of the
//! time every sample comes out as it went in.
//!
//! **A file is on the show's own clock** ([`Ear::lay`]), and each of its samples is heard at its own.
//!
//! While a render has the clock a device is silent, since the film does not go by its time.

use super::engine::{In, Io, SECOND, Unit};
use super::monitor::Monitor;
use super::tape::Stereo;
use super::track::{RATE, middle};
use crate::graph::NodeId;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;

/// How much is kept: two seconds.
const KEPT: usize = RATE as usize * 2;

/// The least there is still to read when the next block comes: 2 ms.
const MARGIN: f64 = RATE as f64 / 500.0;

/// How much more than that is let be.
const SLACK: f64 = RATE as f64 / 200.0;

/// How long it listens before it goes nearer or further, in samples: a second.
const WATCHES: usize = RATE as usize;

/// The most it is read faster or slower: 5 cents, which no ear knows for a bend.
const BEND: f64 = 0.003;

/// How many samples are picked up at once.
const PICKED: usize = 32;

/// How long it takes to come in and to go where what is heard breaks off: 2 ms.
const EASE: usize = super::engine::PUT;

/// Whose an ear is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Whose {
    /// An Audio In's.
    Node(NodeId),
    /// The Main Input's, which every node of it reads.
    Main,
}

/// Where one input's sound is put down and picked up. See the module.
#[derive(Debug, Default)]
pub struct Ear {
    heard: Mutex<Heard>,
    /// How many places in the patches read it.
    readers: AtomicUsize,
}

#[derive(Debug)]
struct Heard {
    /// The last [`KEPT`] samples, each at its number over again.
    ring: Vec<f32>,
    /// How many have come.
    end: u64,
    /// The first of them that goes on to the last.
    from: u64,
    /// How many came at once, of late.
    block: f64,
    /// Where between two samples of the device the last block ended, and its last four, which a
    /// device of another rate is read between.
    phase: f64,
    last: [f32; 4],
    /// When the last block came, and how long before that its last sample was heard, in seconds.
    came: Option<(Instant, f64)>,
    /// The show's sample less its number, for a file.
    clock: Option<i64>,
    /// How loud it is.
    gain: f32,
    /// The number read last.
    read: f64,
}

impl Default for Heard {
    fn default() -> Self {
        Self {
            ring: Vec::new(),
            end: 0,
            from: 0,
            block: 0.0,
            phase: 0.0,
            last: [0.0; 4],
            came: None,
            clock: None,
            gain: 1.0,
            read: 0.0,
        }
    }
}

impl Heard {
    fn put(&mut self, sample: f32) {
        self.ring.resize(KEPT, 0.0);
        self.ring[(self.end % KEPT as u64) as usize] = sample;
        self.end += 1;
        self.from = self.from.max(self.end.saturating_sub(KEPT as u64));
    }

    /// The sample of this number: silence where there is none.
    fn at(&self, i: i64) -> f32 {
        let there = u64::try_from(i).ok();
        let there = there.filter(|i| (self.from..self.end).contains(i));
        there.map_or(0.0, |i| self.ring[(i % KEPT as u64) as usize])
    }

    /// What is `at` this number, between two of them too.
    fn between(&self, at: f64) -> f32 {
        let whole = at.floor();
        let part = (at - whole) as f32;
        let i = whole as i64;
        if part == 0.0 {
            return self.at(i);
        }
        curve([-1, 0, 1, 2].map(|k| self.at(i + k)), part)
    }
}

/// Through four samples, `part` of the way from the second to the third.
fn curve([a, b, c, d]: [f32; 4], part: f32) -> f32 {
    let one = 0.5 * (c - a);
    let two = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let three = 0.5 * (d - a) + 1.5 * (b - c);
    ((three * part + two) * part + one) * part + b
}

/// Every ear there is.
static EARS: Mutex<Vec<(Whose, Weak<Ear>)>> = Mutex::new(Vec::new());

/// The ear of this input: the one its device puts sound into, and the one a patch reads.
pub fn of(whose: Whose) -> Arc<Ear> {
    let mut ears = EARS.lock().unwrap_or_else(PoisonError::into_inner);
    ears.retain(|(_, ear)| ear.strong_count() > 0);
    let there = ears.iter().find(|(held, _)| *held == whose);
    if let Some(ear) = there.and_then(|(_, ear)| ear.upgrade()) {
        return ear;
    }
    let ear = Arc::new(Ear::default());
    ears.push((whose, Arc::downgrade(&ear)));
    ear
}

impl Ear {
    /// Held for as long as a block takes to copy, by either side.
    fn heard(&self) -> MutexGuard<'_, Heard> {
        self.heard.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A device's next block, at its `rate`, the last sample of which was heard `late` seconds ago.
    pub fn push(&self, sound: &[Stereo], rate: u32, late: f64) {
        let mut heard = self.heard();
        if heard.clock.take().is_some() {
            heard.from = heard.end;
        }
        let was = heard.end;
        if rate == RATE {
            for s in sound {
                heard.put(middle(*s));
            }
        } else {
            let step = f64::from(rate) / f64::from(RATE);
            for s in sound {
                heard.last.rotate_left(1);
                heard.last[3] = middle(*s);
                while heard.phase < 1.0 {
                    let v = curve(heard.last, heard.phase as f32);
                    heard.put(v);
                    heard.phase += step;
                }
                heard.phase -= 1.0;
            }
        }
        let came = (heard.end - was) as f64;
        heard.block = came.max(heard.block * 0.999);
        heard.came = Some((Instant::now(), late.max(0.0)));
    }

    /// The next stretch of a file, from sample `at` of the show's clock.
    pub fn lay(&self, at: i64, sound: &[Stereo]) {
        let mut heard = self.heard();
        let clock = at - heard.end as i64;
        if heard.clock.replace(clock) != Some(clock) {
            heard.from = heard.end;
        }
        for s in sound {
            heard.put(middle(*s));
        }
    }

    pub fn set_gain(&self, gain: f32) {
        self.heard().gain = gain;
    }

    /// Whether a patch reads it.
    pub fn is_read(&self) -> bool {
        self.readers.load(Ordering::Relaxed) > 0
    }

    /// Whether a device is heard with it, whose sound comes late, and not a file.
    pub fn is_live(&self) -> bool {
        self.heard().clock.is_none()
    }

    /// How long ago what was read last was heard, in seconds: `None` where nothing is.
    pub fn age(&self) -> Option<f64> {
        let heard = self.heard();
        let is_live = heard.clock.is_none() && is_coming(&heard);
        let (came, late) = heard.came.filter(|_| is_live)?;
        let behind = (heard.end as f64 - heard.read).max(0.0) / SECOND;
        Some(came.elapsed().as_secs_f64() + late + behind)
    }
}

/// The sound of an [`Ear`], in a patch.
pub struct Hearing {
    ear: Arc<Ear>,
    gain: Option<In>,
}

impl Hearing {
    /// What this one hears, as loud as `gain` says.
    pub fn of(whose: Whose, gain: Option<In>) -> Self {
        let ear = of(whose);
        ear.readers.fetch_add(1, Ordering::Relaxed);
        Self { ear, gain }
    }
}

impl Drop for Hearing {
    fn drop(&mut self) {
        self.ear.readers.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Where the reading of an ear has got to.
#[derive(Debug, Clone)]
pub struct Reading {
    picked: [f32; PICKED],
    /// Which of them is next, and how many there are.
    next: usize,
    there: usize,
    /// The number of the next sample, once it has begun.
    at: Option<f64>,
    /// How much of a sample it goes on by.
    step: f64,
    /// How many samples it has listened for, and the least there was to read meanwhile.
    since: usize,
    least: f64,
    /// How much further behind it stays than a block and [`MARGIN`], since it once ran dry.
    more: f64,
    gain: f32,
    /// What it gave last, and how far off what it reads that was where the reading broke off.
    last: f32,
    off: f32,
    easing: usize,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            picked: [0.0; PICKED],
            next: 0,
            there: 0,
            at: None,
            step: 1.0,
            since: 0,
            least: f64::MAX,
            more: 0.0,
            gain: 1.0,
            last: 0.0,
            off: 0.0,
            easing: 0,
        }
    }
}

impl Reading {
    /// The next is not what follows the last.
    fn breaks(&mut self, next: f32) {
        self.off = self.last - next * self.gain;
        self.easing = EASE;
    }

    /// Pick up the next few of a device's.
    fn follow(&mut self, heard: &mut Heard) {
        let end = heard.end as f64;
        let needs = PICKED as f64 * self.step + 2.0;
        let dry = self.at.is_some_and(|at| end - at < needs);
        if dry {
            self.more = (self.more + MARGIN).min(SECOND / 10.0);
        }
        let behind = heard.block + MARGIN + PICKED as f64 + self.more;
        if dry || self.at.is_none() {
            // Not before there is enough for it to go on.
            let there = end - heard.from as f64;
            self.at = None;
            if there < behind.max(needs) || !is_coming(heard) {
                self.picked = [0.0; PICKED];
                if dry {
                    self.breaks(0.0);
                }
                return;
            }
            let at = (end - behind.max(needs)).floor();
            self.at = Some(at);
            (self.step, self.since, self.least) = (1.0, 0, f64::MAX);
            self.breaks(heard.between(at));
        }
        let Some(at) = &mut self.at else { return };
        for v in &mut self.picked {
            *v = heard.between(*at);
            *at += self.step;
        }
        heard.read = *at;
        self.least = self.least.min(end - *at);
        self.since += PICKED;
        if self.since >= WATCHES {
            let spare = self.least - MARGIN;
            let off = if spare > SLACK {
                spare - SLACK / 2.0
            } else if spare < 0.0 {
                spare - MARGIN
            } else {
                0.0
            };
            // Whole samples in the end, so that it is on the samples again after.
            let most = BEND * WATCHES as f64;
            *at = at.round();
            self.step = 1.0 + off.clamp(-most, most).round() / WATCHES as f64;
            (self.since, self.least) = (0, f64::MAX);
        }
    }
}

/// Whether blocks come: a device that is gone leaves what it last said behind.
fn is_coming(heard: &Heard) -> bool {
    let came = heard.came.map(|(came, _)| came.elapsed().as_secs_f64());
    came.is_some_and(|ago| ago < 0.5)
}

impl Unit for Hearing {
    type State = Reading;

    fn start(&self) -> Reading {
        Reading::default()
    }

    fn step(&self, state: &mut Reading, io: &Io<'_>) -> f64 {
        if state.next == state.there {
            (state.next, state.there) = (0, PICKED);
            let mut heard = self.ear.heard();
            if self.gain.is_none() {
                state.gain += (heard.gain - state.gain) * 0.1;
            }
            if let Some(clock) = heard.clock {
                state.at = None;
                let first = io.now() - clock;
                // Not past what has been laid: the rest of it comes with the next frame.
                let left = heard.end as i64 - first;
                state.there = left.clamp(1, PICKED as i64) as usize;
                for (k, v) in (0..).zip(&mut state.picked) {
                    *v = heard.at(first + k);
                }
            } else if Monitor::shared().is_rendering() {
                state.picked = [0.0; PICKED];
            } else {
                state.follow(&mut heard);
            }
        }
        let next = state.picked[state.next];
        state.next += 1;
        if let Some(gain) = self.gain {
            state.gain = io.get(gain) as f32;
        }
        let mut v = next * state.gain;
        if state.easing > 0 {
            state.easing -= 1;
            v += state.off * state.easing as f32 / EASE as f32;
        }
        state.last = v;
        f64::from(v)
    }
}

/// How late each of these is: the furthest of them.
pub fn latest(ears: &[Arc<Ear>]) -> Option<f64> {
    let ages = ears.iter().filter_map(|ear| ear.age());
    ages.reduce(f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;
    use std::sync::atomic::AtomicU32;

    /// An ear of its own, and what a patch hears by it.
    fn hearing() -> (Arc<Ear>, Hearing) {
        static NEXT: AtomicU32 = AtomicU32::new(900_000);
        let whose = Whose::Node(NodeId(NEXT.fetch_add(1, Ordering::Relaxed)));
        (of(whose), Hearing::of(whose, None))
    }

    /// `seconds` of a tone from a device that gives `block` at a time at `rate` and runs `off` too
    /// fast, read 96 at a time.
    fn hear(seconds: f64, (rate, block, off): (u32, usize, f64)) -> Vec<f32> {
        let (ear, hearing) = hearing();
        let mut state = hearing.start();
        let mut out = Vec::new();
        let mut sent = 0;
        while (out.len() as f64) < seconds * SECOND {
            let real = out.len() as f64 / SECOND * f64::from(rate) * (1.0 + off);
            while ((sent + block) as f64) <= real {
                let at = |i: usize| (TAU * 200.0 * i as f64 / f64::from(rate)).sin() as f32 * 0.5;
                let sound: Vec<Stereo> = (sent..sent + block).map(|i| [at(i); 2]).collect();
                ear.push(&sound, rate, 0.0);
                sent += block;
            }
            for _ in 0..96 {
                let io = Io::alone(out.len() as i64);
                out.push(hearing.step(&mut state, &io) as f32);
            }
        }
        out
    }

    /// The most it moves in one sample.
    fn steepest(sound: &[f32]) -> f32 {
        let steps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
        steps.fold(0.0, f32::max)
    }

    #[test]
    fn a_device_is_heard_sample_for_sample_and_without_a_hole() {
        let heard = hear(5.0, (RATE, 480, 0.0));
        let steep = (TAU * 200.0 / SECOND) as f32 * 0.5;
        // It comes in, and may settle once. From there it is the tone.
        assert!(steepest(&heard[RATE as usize..]) < steep * 1.02);
        // As late as a block and a little.
        let begins = heard.iter().position(|v| *v != 0.0).unwrap();
        assert!(begins < 480 * 2 + 300, "{begins}");
        // The same samples as went in, whichever they were.
        let there = &heard[RATE as usize * 4..][..240];
        let first = (0..240).find(|k| {
            let at = |i: usize| (TAU * 200.0 * (i + k) as f64 / SECOND).sin() as f32 * 0.5;
            there
                .iter()
                .enumerate()
                .all(|(i, v)| (v - at(i)).abs() < 1e-5)
        });
        assert!(first.is_some());
    }

    #[test]
    fn a_device_whose_second_is_another_is_followed() {
        for (rate, block, off) in [
            (RATE, 1024, 0.0004),
            (RATE, 512, -0.0004),
            (44_100, 441, 0.0),
        ] {
            let heard = hear(30.0, (rate, block, off));
            let steep = (TAU * 200.0 / SECOND) as f32 * 0.5;
            let most = steepest(&heard[RATE as usize * 3..]);
            assert!(most < steep * 1.05, "{rate} {off}: {most} of {steep}");
        }
    }

    #[test]
    fn a_file_is_heard_at_its_own_samples() {
        let (ear, hearing) = hearing();
        let mut state = hearing.start();
        let mut out = Vec::new();
        for frame in 0..5i64 {
            let from = 1000 + frame * 800;
            let sound: Vec<Stereo> = (from..from + 800).map(|i| [i as f32; 2]).collect();
            ear.lay(from, &sound);
            out.extend(
                (from..from + 800).map(|at| hearing.step(&mut state, &Io::alone(at)) as i64),
            );
        }
        assert_eq!(out, (1000..5000).collect::<Vec<i64>>());
        assert_eq!(ear.age(), None);
    }

    #[test]
    fn it_says_how_late_it_is() {
        let (ear, hearing) = hearing();
        assert_eq!(ear.age(), None);
        let mut state = hearing.start();
        for _ in 0..4 {
            ear.push(&vec![[0.1; 2]; 480], RATE, 0.02);
        }
        for at in 0..32 {
            hearing.step(&mut state, &Io::alone(at));
        }
        // Its own 20 ms, and what is read is a block and 2 ms behind the last of it.
        let age = ear.age().unwrap();
        assert!((0.031..0.06).contains(&age), "{age}");
    }

    /// A device that is gone is not later and later: it has no part in what a take is put back by.
    #[test]
    fn a_device_that_is_gone_is_not_late() {
        let (ear, _hearing) = hearing();
        ear.push(&[[0.1; 2]; 480], RATE, 0.02);
        assert!(ear.age().is_some());
        let long_ago = Instant::now().checked_sub(std::time::Duration::from_secs(5));
        ear.heard().came = long_ago.map(|came| (came, 0.02));
        assert_eq!(ear.age(), None);
    }
}
